//! Intents (docs/design/goals.md, "intent to an outcome"): the person
//! makes one at a device, naming the machine to work it, the project and
//! app, and the delegation of theirs it runs under; that machine works it
//! with a provider session and reports what came of it. Every entry is a
//! kept entry of its author's feed (`network/intent/v1`), so each member
//! holds every intent of the network, in order, and each is applied once.
//!
//! - **intent.make** (an `intent` entry, op make): the person's device
//!   signs `Act::Intend` (the goal's hash, the project, app, delegation,
//!   until, network, a random nonce and the arbiter, on the machine it
//!   names or on `@any`, any machine its delegation names); the id is
//!   that act's hash, so a repeat is the same intent. Only the window signs
//!   one without presence: from anywhere else it needs the person's
//!   presence, which XenoNet asks only at its window. A receiver takes it
//!   only from the feed of the machine whose device signed it.
//! - **The arbiter** is a machine the make names: the maker's by default,
//!   or any the delegation names, so an intent made on a laptop that
//!   sleeps can still be given out. Its assign alone counts.
//! - **intent.take** (an `assign` entry, op take), for an intent for any
//!   machine: sent by each machine whose device the delegation names and
//!   that holds a checkout of the project the person confirmed there,
//!   with the person's signed confirmation of that checkout as its
//!   evidence (`confirm_signed`, `Purpose::CHECKOUT`). Every receiver
//!   checks it; a take from a device the delegation doesn't name, or
//!   without the confirmation, is refused.
//! - **intent.assign** (an `assign` entry): the arbiter gives it to the
//!   machine it names, or, for one for any machine, to the first take it
//!   holds that checks, in its store's order. Taken only from the arbiter.
//!   Never given again: a stuck one ends with the person's cancel. While
//!   the arbiter is away, it stays made, and the list says on whom it
//!   waits.
//! - **The target** decides `Act::Intend` (xenonet-authz) under the
//!   delegation the intent names, from the maker's device, then starts a
//!   provider session in a checkout of the project the person confirmed
//!   there, delegated from the maker: its permission prompts are judged
//!   under that delegation alone (`runs.intent`, kept across restarts).
//!   One held on stale governance is decided again on the next tick.
//! - **Reports** (`report` entries): start (with the agent working it), a
//!   note, done (or failed) with its outcome, from the target; from the
//!   session working it or an actor whose grant names it through the MCP
//!   tools `intent_note` and `intent_done`, decided here first.
//! - **intent.cancel** (an `intent` entry, op cancel) is the person's,
//!   signed by their device, from any of their machines' windows; it stops
//!   the run. Revoking the delegation stops what wasn't started yet, and
//!   the Allows of its run, from the moment this machine holds it.
//! - What another machine says of an intent can come before the intent
//!   does, since each writes its own feed. It is decided once the intent is
//!   here (`came_before`), a cancel before anything is started.
//! - The target starts one when it has room for it, and it stays assigned
//!   until then (`starts::waits`).
//! - An open intent past its `until` expires here, and its run stops.
//! - One whose run a restart of XenoNet cut short fails on the next tick,
//!   and the network is told. One whose run outlived the restart waits for
//!   it: its session may still say what came of it.
//!
//! An intent's goal, notes and outcome are information: shown and stored,
//! never decided on.

use crate::compose::runtime::ground::{self, Carried};
use crate::compose::runtime::network::{net, send};
use crate::compose::runtime::Runtime;
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
use xenonet_api::cores::{CoreError, Reporter, R};
use xenonet_authz::{Act, AppId, DelegationId, Information, IntentId, IntentStep, MachineId, NetworkId, Principal, ProjectId, Resource};
use xenonet_id::codec::{b64, random, sha256, unb64_n};
use xenonet_model::ops::{Kind, To};
use xenonet_os::sync::Locked;
use xenonet_store::intents::{IntentRow, ANY};
use xenonet_store::Db;
use xenonet_text::time::now_ms;

/// The body schema of every intent entry, told apart by its op.
pub const SCHEMA: &str = "network/intent/v1";
/// The most characters of a goal, a note and an outcome.
pub const GOAL_MAX: usize = 4000;
const NOTE_MAX: usize = 2000;
const OUTCOME_MAX: usize = 4000;
/// How long an intent holds when the person doesn't say, and at most.
const DEFAULT_HOURS: f64 = 24.0;
const MAX_HOURS: f64 = 30.0 * 24.0;
const HOUR_MS: f64 = 3600e3;

/// The intents being started here now, so two ticks never start one twice,
/// and those a restart cut short.
pub struct IntentSide {
    working: Mutex<HashSet<String>>,
    /// Held while one is started, from the look for room to its run, so two
    /// given at once don't both take the last place.
    starting: Mutex<()>,
    /// Why each intent given to this machine isn't started yet, as last said.
    waiting: Mutex<HashMap<String, String>>,
    /// The intents that were running when this XenoNet started: the one
    /// that would have heard their runs end is gone, so the tick ends each
    /// once no run works it (`settle`).
    left: Mutex<Vec<String>>,
}

impl IntentSide {
    pub fn open(db: Option<&Db>) -> Self {
        let left = db.and_then(|d| d.intents().ok()).unwrap_or_default().into_iter().filter(|i| i.state == "running").map(|i| i.id).collect();
        Self { working: Mutex::default(), starting: Mutex::default(), waiting: Mutex::default(), left: Mutex::new(left) }
    }
}

/// What a run started for an intent carries: the intent, the delegation it
/// names and the machine it was made on (None for this one).
#[derive(Clone, Debug)]
pub struct Intended {
    pub id: String,
    pub delegation: String,
    pub from: Option<String>,
}

fn status(code: u16, message: impl Into<String>) -> CoreError {
    CoreError::status(code, message)
}

fn db(w: &Runtime) -> Result<Arc<Db>, String> {
    w.setup.db.clone().ok_or_else(|| "this machine has no store".to_string())
}

/// This machine's host id in its network.
fn me(w: &Runtime) -> Option<String> {
    net(w).me().map(|m| m.host)
}

fn text(v: &Value, k: &str) -> Option<String> {
    v.get(k).and_then(Value::as_str).filter(|s| !s.is_empty()).map(str::to_string)
}

fn clip(s: &str, max: usize) -> String {
    s.chars().take(max).collect()
}

/// An intent as the API and the page show it. `target` is `any` for one
/// for any machine; `workedOn` is the machine it was given to.
pub fn json_of(i: &IntentRow, here: Option<&str>) -> Value {
    json!({
        "id": i.id,
        "network": i.network,
        "maker": i.machine,
        "target": if i.any() { "any" } else { i.target.as_str() },
        "any": i.any(),
        "arbiter": i.arbiter,
        "workedOn": i.worked_on(),
        "here": here.is_some() && here == i.worked_on(),
        "project": i.project,
        "app": i.app,
        "goal": i.goal,
        "delegation": i.delegation,
        "until": i.until,
        "state": i.state,
        "agent": i.agent,
        "note": i.note,
        "outcome": i.outcome,
        "madeAt": i.made_at,
        "endedAt": i.ended_at,
    })
}

/// The act that makes an intent, and the resource it's done to: what the
/// person's device signs, and whose hash is its id.
pub fn intend_of(i: &IntentRow) -> Result<(Resource, Act), String> {
    let e = |e: xenonet_authz::AuthzError| e.message;
    let nonce = unb64_n::<16>(&i.nonce).ok_or("an intent's nonce isn't 16 bytes")?;
    let act = Act::Intend {
        goal: sha256(i.goal.as_bytes()),
        project: ProjectId::new(&i.project).map_err(e)?,
        app: AppId::new(&i.app).map_err(e)?,
        delegation: DelegationId::new(&i.delegation).map_err(e)?,
        until: i.until,
        network: NetworkId::new(&i.network).map_err(e)?,
        nonce,
        arbiter: MachineId::new(&i.arbiter).map_err(e)?,
    };
    Ok((Resource::Intent { machine: MachineId::new(&i.target).map_err(e)?, id: None }, act))
}

/// An intent's id: its act's hash.
pub fn id_of(resource: &Resource, act: &Act) -> String {
    xenonet_model::ids::IntentId::of_act(&xenonet_authz::act_hash(resource, act)).as_str().to_string()
}

/// A report's act on the intent `i`, and what it's done to: the intent on
/// the machine working it. A cancel is of the intent as it was made, for any
/// machine if it was: who works it may not be known yet where the person
/// cancels it, and their signature has to hold on every machine.
fn report_of(i: &IntentRow, step: IntentStep) -> Result<(Resource, Act), String> {
    let id = IntentId::new(&i.id).map_err(|e| e.message)?;
    let on = if step == IntentStep::Cancel { None } else { i.worked_on() };
    let target = MachineId::new(on.unwrap_or(&i.target)).map_err(|e| e.message)?;
    Ok((Resource::Intent { machine: target, id: Some(id.clone()) }, Act::Report { intent: id, step }))
}

/// The person's authority for an act on an intent: their device's
/// signature, at the window. Anywhere else it would need their presence,
/// which this machine asks for only at its window, so it's refused.
fn signed(w: &Runtime, at_window: bool, resource: &Resource, act: &Act, reason: &str) -> Result<Value, CoreError> {
    let gov = ground::governance(w).ok_or_else(|| status(409, "this machine's governance isn't plugged in, so it makes no intents"))?;
    let identity = gov.identity();
    if !at_window {
        return match identity.prove(false, "intend", &xenonet_authz::act_hash(resource, act), reason, gov.facts().now) {
            Err(e) => Err(status(403, format!("an intent is signed as you: in XenoNet's window your device signs it, and anywhere else it needs your presence ({})", e.message))),
            Ok(_) => Err(status(403, "an intent is signed as you, in XenoNet's window")),
        };
    }
    ground::authority(&identity, true, resource, act, reason, gov.facts().now).map_err(|why| status(403, why))
}

// ---------- making, cancelling, listing ----------

/// The delegation of the person's an intent made here for `target` runs
/// under: `named`, or the first unended one for starts naming this
/// machine's device and `target`'s (this machine's alone for any machine).
fn pick_delegation(w: &Runtime, target: &str, named: Option<&str>) -> Result<String, CoreError> {
    let gov = ground::governance(w).ok_or_else(|| status(409, "this machine's governance isn't plugged in"))?;
    let facts = gov.facts();
    let identity = gov.identity();
    let here = identity.device_id().ok_or_else(|| status(409, "this machine has no device of yours, so it makes no intents"))?;
    let theirs = MachineId::new(target).ok().and_then(|m| xenonet_authz::Ground::device_of(&facts, &m)).map(|d| d.as_str().to_string());
    let chain = identity.chain();
    let person = chain.person().ok_or_else(|| status(409, "this machine has no identity of yours yet: make or join a network from XenoNet's window"))?;
    let found = person.delegations.values().map(|(d, _)| d).find(|d| {
        named.is_none_or(|n| d.id == n) && d.until > facts.now && d.covers("start") && d.devices.has(&here) && (target == ANY || theirs.as_ref().is_some_and(|t| d.devices.has(t)))
    });
    match (found, named) {
        (Some(d), _) => Ok(d.id.clone()),
        (None, Some(n)) => Err(status(409, format!("your delegation {n} doesn't name this machine's device and {target}'s for starts, or it ended"))),
        (None, None) => {
            Err(status(409, format!("no delegation of yours names this machine's device and {target}'s for starts: set {target} to Delegated in Machines, which issues one")))
        }
    }
}

/// The person's new intent, made here: kept, told to the network as an
/// entry of this machine's feed, and given to the machine it names.
pub fn make(w: &Runtime, body: &Value, at_window: bool) -> R<Value> {
    // An intent belongs to one network, which everything done for it is
    // done in. This machine in several, the request says which.
    let networks = net(w).live_networks();
    let named = text(body, "network");
    let network = match (networks.as_slice(), named.as_deref()) {
        ([], _) => return Err(status(409, "an intent travels in your network: make or join one first")),
        ([one], None) => one.network.clone(),
        (_, None) => {
            let names = networks.iter().map(|m| format!("{} ({})", m.name, m.network)).collect::<Vec<_>>().join(", ");
            return Err(status(409, format!("this machine is in several networks ({names}): say which the intent is for with network")));
        }
        (_, Some(n)) => match networks.iter().filter(|m| m.network == n || m.name == n).collect::<Vec<_>>().as_slice() {
            [one] => one.network.clone(),
            [] => return Err(status(404, format!("this machine isn't in a network called {n}"))),
            _ => return Err(status(409, format!("two of this machine's networks are called {n}: say which by its id"))),
        },
    };
    xenonet_net::ground::within(&network, || make_in_network(w, body, at_window))
}

fn make_in_network(w: &Runtime, body: &Value, at_window: bool) -> R<Value> {
    let gov = ground::governance(w).ok_or_else(|| status(409, "this machine's governance isn't plugged in, so it makes no intents"))?;
    let facts = gov.facts();
    let (Some(here), Some(network)) = (me(w), facts.network()) else {
        return Err(status(409, "an intent travels in your network: make or join one first"));
    };
    let goal = text(body, "goal").ok_or_else(|| status(400, "say what the intent is for: its goal"))?;
    if goal.chars().count() > GOAL_MAX {
        return Err(status(400, format!("a goal is at most {GOAL_MAX} characters")));
    }
    let target = text(body, "target").map_or_else(|| here.clone(), |t| if t == "any" { ANY.to_string() } else { t });
    let known = target == here || target == ANY || facts.view.as_ref().is_some_and(|v| v.member(&target).is_some());
    if !known {
        return Err(status(400, format!("{target} isn't a machine in your network")));
    }
    let arbiter = text(body, "arbiter").unwrap_or_else(|| here.clone());
    let project = text(body, "project").ok_or_else(|| status(400, "say which project it's worked in: a prj_ id"))?;
    xenonet_model::ids::ProjectId::parse(&project).map_err(|_| status(400, format!("{project} isn't a project's id")))?;
    // Its goal travels in the network, so only one that is shown the project.
    if !shown_in(w, network.as_str(), &project) {
        return Err(status(409, format!("{project} isn't shared into this network, so an intent for it can't travel there: share it first, or pick another network")));
    }
    // The app as a start takes it: the registry's first when none is named.
    let app = xenonet_engine::delivery::starts::request(&json!({ "app": text(body, "app"), "prompt": goal })).map_err(|e| status(400, e))?.app;
    let hours = body.get("hours").and_then(Value::as_f64).unwrap_or(DEFAULT_HOURS);
    if !(hours > 0.0 && hours <= MAX_HOURS) {
        return Err(status(400, format!("an intent holds for more than no time and at most {MAX_HOURS} hours")));
    }
    let delegation = pick_delegation(w, &target, text(body, "delegation").as_deref())?;
    // The arbiter: this machine, or one the delegation names.
    if arbiter != here {
        let device = facts.view.as_ref().and_then(|v| v.member(&arbiter)).map(|m| m.device.clone());
        let Some(device) = device else { return Err(status(400, format!("{arbiter} isn't a machine in your network"))) };
        let named = device.is_some_and(|d| names_device(&gov.identity(), &gov.identity().person_id().unwrap_or_default(), &delegation, &d, facts.now));
        if !named {
            return Err(status(400, format!("{arbiter} can't be the arbiter: your delegation {delegation} doesn't name its device")));
        }
    }
    let now = facts.now;
    let nonce = random::<16>().map_err(|e| status(500, e.message))?;
    let mut row = IntentRow {
        id: String::new(),
        network: network.as_str().to_string(),
        person: gov.identity().person_id().unwrap_or_default(),
        device: String::new(),
        machine: here.clone(),
        delegation,
        project,
        app,
        target: target.clone(),
        goal,
        until: now + (hours * HOUR_MS) as i64,
        state: "made".into(),
        agent: None,
        note: None,
        outcome: None,
        nonce: b64(&nonce),
        authority: String::new(),
        made_at: now,
        ended_at: None,
        arbiter: arbiter.clone(),
        assigned: None,
    };
    let (resource, act) = intend_of(&row).map_err(|e| status(400, e))?;
    let whom = if row.any() { "any machine your delegation names".to_string() } else { target.clone() };
    let authority = signed(w, at_window, &resource, &act, &format!("ask {whom} to work an intent of yours"))?;
    row.id = id_of(&resource, &act);
    row.device = authority["person"]["device"].as_str().unwrap_or_default().to_string();
    row.authority = authority.to_string();
    let db = db(w).map_err(|e| status(500, e))?;
    db.put_intent(&row).map_err(|e| status(500, e.message))?;
    send(w, To::All, Kind::Intent, make_body(&row, &authority));
    w.log("info", "intent", &format!("you made {} for {whom}", row.id));
    if arbiter == here && !row.any() {
        // This machine is its arbiter: it gives it to the machine it names.
        give(w, &db, &row, &target);
    } else if row.any() {
        // This machine may take it too, and as its arbiter gives it out.
        offer(w, &db, &row.id);
        arbitrate(w, &db, &row.id);
    }
    changed(w);
    let kept = db.intent(&row.id).map_err(|e| status(500, e.message))?.unwrap_or(row);
    Ok(json_of(&kept, Some(&here)))
}

/// intent.make's body: the intent and the person's signature over it.
pub fn make_body(i: &IntentRow, authority: &Value) -> Value {
    json!({
        "schema": SCHEMA, "op": "make", "id": i.id, "goal": i.goal, "project": i.project, "app": i.app,
        "target": i.target, "delegation": i.delegation, "until": i.until, "network": i.network,
        "nonce": i.nonce, "arbiter": i.arbiter, "at": i.made_at, "authority": authority,
    })
}

/// The arbiter gives a named intent to its target: kept, told to the
/// network (every member holds who works it, this machine too), and
/// worked when the target is this machine.
fn give(w: &Runtime, db: &Db, i: &IntentRow, target: &str) {
    let Some(here) = me(w) else { return };
    send_assign(w, i, target);
    let _ = db.move_intent(&i.id, &["made"], "assigned", now_ms() as i64);
    if target == here {
        work_soon(w, &i.id);
    }
}

fn send_assign(w: &Runtime, i: &IntentRow, target: &str) {
    send(w, To::All, Kind::Assign, json!({ "schema": SCHEMA, "op": "assign", "intent": i.id, "target": target, "until": i.until }));
}

fn send_take(w: &Runtime, i: &IntentRow, evidence: &Value) {
    send(w, To::All, Kind::Assign, json!({ "schema": SCHEMA, "op": "take", "intent": i.id, "until": i.until, "evidence": evidence }));
}

/// Whether this machine's feed says its `op` (a take, an assign) of `i`.
/// What applying an entry sends is written after the state it announces is
/// kept (`network::send_in`), so a stop between the two leaves the state
/// alone. The tick then sends it, and one sent twice is taken once.
fn told(db: &Db, i: &IntentRow, op: &str) -> bool {
    db.feed_out_on_intent(&i.network, xenonet_net::feed::Kind::Assign, &i.id).map_or(true, |l| l.iter().any(|e| e.body["op"] == op))
}

/// The person's cancel of an intent, from this machine's window: kept,
/// told to the network, and the run stopped when it's worked here.
pub fn cancel(w: &Runtime, id: &str, at_window: bool) -> R<Value> {
    let db = db(w).map_err(|e| status(500, e))?;
    let i = db.intent(id).map_err(|e| status(500, e.message))?.ok_or_else(|| status(404, format!("this machine holds no intent {id}")))?;
    if !i.open() {
        return Err(status(409, format!("{id} has ended: it's {}", i.state)));
    }
    // Told in the network the intent belongs to, and no other.
    let network = i.network.clone();
    xenonet_net::ground::within(&network, || cancel_here(w, &db, i, at_window))
}

fn cancel_here(w: &Runtime, db: &Db, i: IntentRow, at_window: bool) -> R<Value> {
    let id = i.id.as_str();
    let (resource, act) = report_of(&i, IntentStep::Cancel).map_err(|e| status(400, e))?;
    let authority = signed(w, at_window, &resource, &act, &format!("cancel an intent of yours on {}", i.target))?;
    let now = now_ms() as i64;
    db.move_intent(id, &["made", "assigned", "running"], "cancelled", now).map_err(|e| status(500, e.message))?;
    send(w, To::All, Kind::Intent, json!({ "schema": SCHEMA, "op": "cancel", "intent": id, "until": i.until, "authority": authority }));
    if me(w).is_some_and(|m| i.worked_on() == Some(m.as_str())) {
        stop_run(w, id);
    }
    w.log("info", "intent", &format!("you cancelled {id}"));
    changed(w);
    let kept = db.intent(id).map_err(|e| status(500, e.message))?.unwrap_or(i);
    Ok(json_of(&kept, me(w).as_deref()))
}

/// The intents this machine keeps (with who took each one for any machine,
/// and on whom one not given out waits), and what a new one may name: the
/// machines (this one first), the person's delegations for starts, and
/// the projects with a checkout here they confirmed.
pub fn list(w: &Runtime) -> R<Value> {
    let db = db(w).map_err(|e| status(500, e))?;
    let here = me(w);
    let online: Vec<String> = net(w).hosts().into_iter().filter(|h| h.online).map(|h| h.id).collect();
    let intents: Vec<Value> = db
        .intents()
        .map_err(|e| status(500, e.message))?
        .iter()
        .map(|i| {
            let mut v = json_of(i, here.as_deref());
            v["takes"] = json!(db.takes(&i.id).unwrap_or_default().into_iter().map(|t| t.machine).collect::<Vec<_>>());
            // Not given out yet: on whom it waits, and whether that machine
            // is there to give it.
            if i.state == "made" {
                let there = here.as_deref() == Some(i.arbiter.as_str()) || online.contains(&i.arbiter);
                v["waiting"] = json!({ "on": i.arbiter, "online": there });
            }
            // Given to this machine, which can't start it yet: why.
            if i.state == "assigned" {
                if let Some(why) = w.intents.waiting.locked().get(&i.id) {
                    v["held"] = json!(why);
                }
            }
            v
        })
        .collect();
    let gov = ground::governance(w);
    let mut machines: Vec<String> = here.iter().cloned().collect();
    if let Some(v) = gov.as_ref().and_then(|g| g.facts().view) {
        machines.extend(v.members.keys().filter(|h| Some(*h) != here.as_ref()).cloned());
    }
    let now = now_ms() as i64;
    let delegations: Vec<Value> = gov
        .as_ref()
        .and_then(|g| g.identity().chain().person().map(|p| p.delegations.values().map(|(d, _)| d.clone()).collect::<Vec<_>>()))
        .unwrap_or_default()
        .into_iter()
        .filter(|d| d.until > now && d.covers("start"))
        .map(|d| json!({ "id": d.id, "until": d.until, "devices": match &d.devices { xenonet_net::identity::person::DeviceSet::All => json!("all"), xenonet_net::identity::person::DeviceSet::Only(l) => json!(l) } }))
        .collect();
    // `signed`: the person's device confirmed this machine's checkout of
    // it (`checkout`, which the window confirms again to sign it), so this
    // machine takes intents for any machine in it.
    let projects: Vec<Value> = db
        .confirmed_projects(None)
        .unwrap_or_default()
        .iter()
        .map(|p| {
            let checkout = db.confirmed_checkouts_of(p).ok().and_then(|l| l.into_iter().next()).map(|c| c.id.as_str().to_string());
            json!({ "id": p.as_str(), "name": db.project(p).ok().flatten().map(|x| x.name), "checkout": checkout, "signed": db.confirmation(p.as_str()).ok().flatten().is_some() })
        })
        .collect();
    // This machine's networks, which a new intent has to choose between
    // when there is more than one.
    let networks: Vec<Value> = net(w).live_networks().into_iter().map(|m| json!({ "id": m.network, "name": m.name })).collect();
    Ok(json!({ "here": here, "intents": intents, "machines": machines, "networks": networks, "delegations": delegations, "projects": projects }))
}

/// The page hears that the intents changed.
fn changed(w: &Runtime) {
    w.emit(xenonet_api::From::Engine, "intents", json!({ "at": now_ms() }));
}

// ---------- from other machines ----------

/// Whether `network` is shown `project`: an intent is kept, offered,
/// taken, given and worked only in a network that is, whoever made it.
fn shown_in(w: &Runtime, network: &str, project: &str) -> bool {
    ground::governance(w).is_some_and(|g| g.sharing(network).shows_project(project))
}

/// The project an intent is for, as what a frame about it reaches.
fn project_of(i: &IntentRow) -> Result<xenonet_authz::Reaching, String> {
    ProjectId::new(&i.project).map(xenonet_authz::Reaching::Project).map_err(|e| e.message)
}

/// An `intent` entry of `host`'s feed: an intent made there, or the
/// person's cancel of one.
pub(crate) fn intent_in(w: &Runtime, host: &str, body: &Value) -> Result<(), String> {
    match body.get("op").and_then(Value::as_str) {
        Some("make") => make_in(w, host, body),
        Some("cancel") => cancel_in(w, host, body),
        _ => Err("an intent entry is a make or a cancel".into()),
    }
}

/// An intent made on `host`: taken when the person's device on `host`
/// signed it, for a machine of the network, before it ends; kept once.
fn make_in(w: &Runtime, host: &str, b: &Value) -> Result<(), String> {
    let field = |k: &str| text(b, k).ok_or_else(|| format!("an intent without its {k}"));
    let mut row = IntentRow {
        id: field("id")?,
        network: field("network")?,
        person: String::new(),
        device: String::new(),
        machine: host.to_string(),
        delegation: field("delegation")?,
        project: field("project")?,
        app: field("app")?,
        target: field("target")?,
        goal: field("goal")?,
        until: b.get("until").and_then(Value::as_i64).ok_or("an intent without its until")?,
        state: "made".into(),
        agent: None,
        note: None,
        outcome: None,
        nonce: field("nonce")?,
        authority: String::new(),
        made_at: b.get("at").and_then(Value::as_i64).unwrap_or(0),
        ended_at: None,
        arbiter: field("arbiter")?,
        assigned: None,
    };
    if row.goal.chars().count() > GOAL_MAX {
        return Err("a goal longer than an intent's".into());
    }
    let (resource, act) = intend_of(&row)?;
    if id_of(&resource, &act) != row.id {
        return Err("an intent whose id isn't its act's hash".into());
    }
    let db = db(w)?;
    if db.intent(&row.id).map_err(|e| e.message)?.is_some() {
        return Ok(());
    }
    let g = ground::ground(w, None).ok_or("this machine's governance isn't plugged in")?;
    if g.facts.network().is_none_or(|n| n.as_str() != row.network) {
        return Err(format!("{} travels in another network", row.id));
    }
    // Neither kept nor passed on for a project its network isn't shown, in
    // the words of an id nobody has.
    if !shown_in(w, &row.network, &row.project) {
        return Err(xenonet_authz::NOT_SEEN.to_string());
    }
    // Only from the feed of the machine whose device signed it.
    let authority = b.get("authority").cloned().unwrap_or_else(|| json!({}));
    let carried = Carried::parse(&authority);
    let device = carried.person.as_ref().map(|(_, d, _)| d.clone()).ok_or("an intent comes with the person's device's signature")?;
    let on_host = g.facts.view.as_ref().and_then(|v| v.member(host)).and_then(|m| m.device.clone());
    if on_host.as_deref() != Some(device.as_str()) {
        return Err(format!("{} was signed by a device that isn't {host}'s, so {host} doesn't speak for it", row.id));
    }
    let known = row.any() || g.facts.view.as_ref().is_some_and(|v| v.member(&row.target).is_some());
    if !known {
        return Err(format!("{} names {}, which isn't in the network", row.id, row.target));
    }
    if g.facts.view.as_ref().is_none_or(|v| v.member(&row.arbiter).is_none()) {
        return Err(format!("{} names {} as its arbiter, which isn't in the network", row.id, row.arbiter));
    }
    let Principal::Person(signed) = ground::person(w, &g, Some(host), &carried, &resource, &act)? else {
        return Err("an intent is the person's".into());
    };
    row.person = signed.person().as_str().to_string();
    row.device = device;
    row.authority = authority.to_string();
    if row.until < g.facts.now {
        w.log("info", "intent", &format!("{} from {host} had ended before it came", row.id));
        return Ok(());
    }
    db.put_intent(&row).map_err(|e| e.message)?;
    // The person cancelled it at another machine, whose feed came first: the
    // cancel is decided now, before anything can be done about the intent.
    came_before(w, &db, &row, xenonet_net::feed::Kind::Intent, cancel_in);
    // Assigns that came before it, decided now as they would have been.
    for (from, target) in db.take_held_assigns(&row.id).unwrap_or_default() {
        let b = json!({ "schema": SCHEMA, "op": "assign", "intent": row.id, "target": target });
        if let Err(why) = given_in(w, &from, &b) {
            w.log("warn", "intent", &format!("an assign of {} held for it wasn't taken: {why}", row.id));
        }
    }
    let here = me(w);
    let made = db.intent(&row.id).ok().flatten().is_some_and(|i| i.state == "made");
    if made && here.as_deref() == Some(row.arbiter.as_str()) && !row.any() {
        give(w, &db, &row, &row.target);
    }
    if row.any() {
        offer(w, &db, &row.id);
        arbitrate(w, &db, &row.id);
    }
    // What the machine working it said of it before it came here. For one for
    // any machine, that is decided once it's known who works it (`given_in`).
    if !row.any() {
        came_before(w, &db, &row, xenonet_net::feed::Kind::Report, report_in);
    }
    changed(w);
    Ok(())
}

/// The entries of `kind` on the intent `i` that came before this machine
/// could decide them, each decided now by `take`, as its author's, while the
/// intent is open. The feeds of the machines that speak of an intent travel
/// apart from its maker's, and an entry is offered once.
fn came_before(w: &Runtime, db: &Db, i: &IntentRow, kind: xenonet_net::feed::Kind, take: fn(&Runtime, &str, &Value) -> Result<(), String>) {
    let Some(view) = ground::ground(w, None).and_then(|g| g.facts.view) else { return };
    for e in db.feed_in_on_intent(&i.network, kind, &i.id).unwrap_or_default() {
        let Some(host) = view.by_machine(&e.author).map(|m| m.id.clone()) else { continue };
        if !db.intent(&i.id).ok().flatten().is_some_and(|i| i.open()) {
            return;
        }
        if let Err(why) = take(w, &host, &e.body) {
            w.log("info", "intent", &format!("a {} on {} from {host} that came before it wasn't taken: {why}", kind.as_str(), i.id));
        }
    }
}

/// An `assign` entry of `host`'s feed: a machine's take of an intent for
/// any machine, or the arbiter giving one out.
pub(crate) fn assign_in(w: &Runtime, host: &str, b: &Value) -> Result<(), String> {
    match b.get("op").and_then(Value::as_str) {
        Some("take") => take_in(w, host, b),
        Some("assign") | None => given_in(w, host, b),
        _ => Err("an assign entry is a take or an assign".into()),
    }
}

/// The arbiter gave an intent to a machine: taken only from the arbiter,
/// once; worked when it's this one.
fn given_in(w: &Runtime, host: &str, b: &Value) -> Result<(), String> {
    let id = text(b, "intent").ok_or("an assign without its intent")?;
    let target = text(b, "target").ok_or("an assign without its target")?;
    let db = db(w)?;
    let Some(i) = db.intent(&id).map_err(|e| e.message)? else {
        // The arbiter's feed came before the maker's: held until the
        // intent does.
        db.hold_assign(&id, host, &target, now_ms() as i64).map_err(|e| e.message)?;
        return Ok(());
    };
    in_its_network(&i)?;
    if i.arbiter != host {
        return Err(format!("an assign of {id} from {host}: only {}, its arbiter, assigns it", i.arbiter));
    }
    let now = now_ms() as i64;
    if i.any() {
        // To a machine whose device the delegation names; and to one
        // machine only, ever.
        let g = ground::ground(w, None).ok_or("this machine's governance isn't plugged in")?;
        let device = g.facts.view.as_ref().and_then(|v| v.member(&target)).and_then(|m| m.device.clone()).ok_or_else(|| format!("{target} has no device of the person's"))?;
        let gov = ground::governance(w).ok_or("this machine's governance isn't plugged in")?;
        if !names_device(&gov.identity(), &i.person, &i.delegation, &device, now) {
            return Err(format!("an assign of {id} to {target}, whose device its delegation doesn't name"));
        }
        if !db.assign_intent(&id, &target, now).map_err(|e| e.message)? {
            return match i.assigned {
                Some(a) if a == target => Ok(()),
                Some(a) => Err(format!("an assign of {id} to {target}: it was given to {a}, and is never given again")),
                None => Err(format!("an assign of {id}, which is {} here", i.state)),
            };
        }
        // A cancel and a report name the machine it's worked on, so one that
        // came before this assign couldn't be decided until now.
        came_before(w, &db, &i, xenonet_net::feed::Kind::Intent, cancel_in);
        came_before(w, &db, &i, xenonet_net::feed::Kind::Report, report_in);
    } else {
        if target != i.target {
            return Err(format!("an assign of {id} to another machine than it names"));
        }
        db.move_intent(&id, &["made"], "assigned", now).map_err(|e| e.message)?;
    }
    changed(w);
    if me(w).as_deref() == Some(target.as_str()) {
        work_soon(w, &id);
    }
    Ok(())
}

// ---------- intents for any machine ----------

/// The words the person's device signs to confirm this machine's checkout
/// of `project` (`Purpose::CHECKOUT`).
fn confirmation_words(person: &str, project: &str, device: &str, at: i64) -> Vec<u8> {
    format!("{person}\n{project}\n{device}\n{at}").into_bytes()
}

/// The person confirmed a checkout of `project` here, at the window: their
/// device signs it, and the signature is kept, the evidence this
/// machine's takes carry.
pub fn confirm_signed(w: &Runtime, project: &str) -> Result<(), String> {
    let gov = ground::governance(w).ok_or("this machine isn't in a network: nothing to sign the checkout for")?;
    let identity = gov.identity();
    let person = identity.person_id().ok_or("this machine has no identity of yours")?;
    let at = now_ms() as i64;
    let device = identity.device_id().ok_or("this machine has no device of yours")?;
    let (device, sig) = identity
        .sign_as_person(
            true,
            xenonet_id::sign::Purpose::CHECKOUT,
            &confirmation_words(&person, project, &device, at),
            "confirm this checkout is yours, so it can take your intents",
        )
        .map_err(|e| e.message)?;
    db(w)?.put_confirmation(&xenonet_store::intents::Confirmation { project: project.to_string(), device, at, sig: b64(&sig) }).map_err(|e| e.message)
}

/// Whether the person's delegation `delegation` names `device`, covers
/// starts, and holds at `now`.
fn names_device(identity: &xenonet_net::identity::Identity, person: &str, delegation: &str, device: &str, now: i64) -> bool {
    identity
        .chain_of(person)
        .and_then(|c| c.person().and_then(|p| p.delegations.get(delegation).map(|(d, _)| d.until > now && d.covers("start") && d.devices.has(device))))
        .unwrap_or(false)
}

/// Whether `host`'s take of `i`, with `evidence`, stands: the intent is
/// for any machine and open, the delegation names `host`'s device (as
/// the network's chain has it), and the evidence is the person's
/// confirmation of `host`'s checkout of the project, signed by that
/// device.
fn check_take(w: &Runtime, i: &IntentRow, host: &str, evidence: &Value) -> Result<(), String> {
    if !i.any() || !i.open() {
        return Err(format!("{} isn't an open intent for any machine", i.id));
    }
    if !shown_in(w, &i.network, &i.project) {
        return Err(xenonet_authz::NOT_SEEN.to_string());
    }
    let g = ground::ground(w, None).ok_or("this machine's governance isn't plugged in")?;
    let device = g.facts.view.as_ref().and_then(|v| v.member(host)).and_then(|m| m.device.clone()).ok_or_else(|| format!("{host} has no device of the person's"))?;
    let gov = ground::governance(w).ok_or("this machine's governance isn't plugged in")?;
    let identity = gov.identity();
    if !names_device(&identity, &i.person, &i.delegation, &device, g.facts.now) {
        return Err(format!("a take of {} from {host}, whose device the delegation {} doesn't name", i.id, i.delegation));
    }
    let no = || format!("a take of {} from {host} without the person's confirmation of a checkout of {} there", i.id, i.project);
    let (project, by, at, sig) = (text(evidence, "project"), text(evidence, "device"), evidence.get("at").and_then(Value::as_i64), text(evidence, "sig"));
    let (Some(project), Some(by), Some(at), Some(sig)) = (project, by, at, sig.and_then(|s| xenonet_id::codec::unb64(&s))) else { return Err(no()) };
    if project != i.project || by != device {
        return Err(no());
    }
    let key = identity.active_device(&i.person, &by).ok_or_else(no)?.key;
    if !key.verify(xenonet_id::sign::Purpose::CHECKOUT, &confirmation_words(&i.person, &project, &by, at), &sig) {
        return Err(no());
    }
    Ok(())
}

/// This machine takes the intent for any machine `id` when it may: its
/// device is one the delegation names, and it holds a checkout of the
/// project the person confirmed here, with their signature. Once, and
/// told again only when its feed doesn't say it.
fn offer(w: &Runtime, db: &Db, id: &str) {
    let (Some(here), Ok(Some(i))) = (me(w), db.intent(id)) else { return };
    if !i.any() || i.state != "made" || i.assigned.is_some() || !shown_in(w, &i.network, &i.project) {
        return;
    }
    if let Some(mine) = db.takes(id).unwrap_or_default().into_iter().find(|t| t.machine == here) {
        if !told(db, &i, "take") {
            send_take(w, &i, &serde_json::from_str(&mine.evidence).unwrap_or(Value::Null));
        }
        return;
    }
    let Some(gov) = ground::governance(w) else { return };
    let identity = gov.identity();
    let Some(device) = identity.device_id() else { return };
    if !names_device(&identity, &i.person, &i.delegation, &device, now_ms() as i64) {
        return;
    }
    let confirmed = db
        .checkouts()
        .unwrap_or_default()
        .into_iter()
        .any(|c| c.machine == xenonet_store::projects::LOCAL && c.project.as_str() == i.project && c.confirmed && c.gone_at.is_none());
    let Some(c) = db.confirmation(&i.project).ok().flatten().filter(|c| confirmed && c.device == device) else { return };
    let evidence = json!({ "project": c.project, "device": c.device, "at": c.at, "sig": c.sig });
    if !db.add_take(id, &here, &evidence.to_string(), now_ms() as i64).unwrap_or(false) {
        return;
    }
    send_take(w, &i, &evidence);
    w.log("info", "intent", &format!("{here} took {id}"));
}

/// Whether the frame in hand is of the network `i` belongs to: an intent is
/// taken and given out only in its own network, and a take or an assign that
/// came in another is none of its business.
fn in_its_network(i: &IntentRow) -> Result<(), String> {
    match xenonet_net::ground::current() {
        Some(n) if n == i.network => Ok(()),
        _ => Err(format!("{} belongs to another network than the one this came in", i.id)),
    }
}

/// A machine's take of an intent for any machine: checked and kept, or
/// refused; kept as it came when the intent hasn't reached this machine
/// yet, and checked when the arbiter goes through it.
fn take_in(w: &Runtime, host: &str, b: &Value) -> Result<(), String> {
    let id = text(b, "intent").ok_or("a take without its intent")?;
    let evidence = b.get("evidence").cloned().unwrap_or(Value::Null);
    let db = db(w)?;
    match db.intent(&id).map_err(|e| e.message)? {
        Some(i) => {
            in_its_network(&i)?;
            check_take(w, &i, host, &evidence)?;
        }
        // Before the intent: the project the take names is the one it
        // vouches for, which the network it came in must be shown.
        None => {
            let network = xenonet_net::ground::current().ok_or("a take outside a network's frame")?;
            if text(&evidence, "project").is_some_and(|p| !shown_in(w, &network, &p)) {
                return Err(xenonet_authz::NOT_SEEN.to_string());
            }
        }
    }
    db.add_take(&id, host, &evidence.to_string(), now_ms() as i64).map_err(|e| e.message)?;
    arbitrate(w, &db, &id);
    changed(w);
    Ok(())
}

/// As the arbiter of an intent for any machine not given out yet: gives it
/// to the first take it holds that checks, in its store's order.
fn arbitrate(w: &Runtime, db: &Db, id: &str) {
    let (Some(here), Ok(Some(i))) = (me(w), db.intent(id)) else { return };
    if i.arbiter != here || !i.any() || i.state != "made" || i.assigned.is_some() {
        return;
    }
    for t in db.takes(id).unwrap_or_default() {
        let evidence = serde_json::from_str::<Value>(&t.evidence).unwrap_or(Value::Null);
        if let Err(why) = check_take(w, &i, &t.machine, &evidence) {
            w.log("info", "intent", &format!("a take of {id} was passed over: {why}"));
            continue;
        }
        if !db.assign_intent(id, &t.machine, now_ms() as i64).unwrap_or(false) {
            return;
        }
        // In the intent's network, whichever network the take came in.
        xenonet_net::ground::within(&i.network, || send_assign(w, &i, &t.machine));
        w.log("info", "intent", &format!("{here} gave {id} to {}", t.machine));
        changed(w);
        if t.machine == here {
            work_soon(w, id);
        }
        return;
    }
}

/// The person's cancel, signed by their device, from any of their
/// machines: decided here, kept, and the run stopped when it's worked
/// here.
fn cancel_in(w: &Runtime, host: &str, b: &Value) -> Result<(), String> {
    let id = text(b, "intent").ok_or("a cancel without its intent")?;
    let db = db(w)?;
    // One that came before its intent is decided when the intent comes
    // (`came_before`).
    let Some(i) = db.intent(&id).map_err(|e| e.message)? else { return Ok(()) };
    if !i.open() {
        return Ok(());
    }
    let (resource, act) = report_of(&i, IntentStep::Cancel)?;
    let g = ground::ground(w, None).ok_or("this machine's governance isn't plugged in")?;
    let carried = Carried::parse(b.get("authority").unwrap_or(&Value::Null));
    let p = ground::person(w, &g, Some(host), &carried, &resource, &act)?;
    // A cancel carries nothing of the project and only narrows, so it is
    // held to no sharing: a project unshared since the intent started can
    // still be stopped by the person who asked for it.
    ground::judge(&g, &ground::remote(&g, p, resource, act).reaching(xenonet_authz::Reaching::Nothing), None)?;
    db.move_intent(&id, &["made", "assigned", "running"], "cancelled", now_ms() as i64).map_err(|e| e.message)?;
    if me(w).is_some_and(|m| i.worked_on() == Some(m.as_str())) {
        stop_run(w, &id);
    }
    w.log("info", "intent", &format!("you cancelled {id} at {host}"));
    changed(w);
    Ok(())
}

/// A report on an intent from the machine it's worked on.
pub(crate) fn report_in(w: &Runtime, host: &str, b: &Value) -> Result<(), String> {
    let id = text(b, "intent").ok_or("a report without its intent")?;
    let step = b.get("op").and_then(Value::as_str).and_then(IntentStep::parse).filter(|s| *s != IntentStep::Cancel).ok_or("a report is a start, a note or done")?;
    let db = db(w)?;
    // As a cancel, it is decided when its intent comes.
    let Some(i) = db.intent(&id).map_err(|e| e.message)? else { return Ok(()) };
    let (resource, act) = report_of(&i, step)?;
    let g = ground::ground(w, None).ok_or("this machine's governance isn't plugged in")?;
    ground::judge(&g, &ground::remote(&g, Principal::Machine { id: ground::machine(host)? }, resource, act).reaching(project_of(&i)?), None)?;
    took(&db, &i, step, b)?;
    // The run that machine started for the intent is its own, for the
    // prompts it will send: only when this machine made the intent or
    // arbitrates it (they asked for the run), and only the machine the
    // intent is worked on, in the network the intent belongs to.
    if step == IntentStep::Start
        && me(w).is_some_and(|m| i.machine == m || i.arbiter == m)
        && i.worked_on() == Some(host)
        && xenonet_net::ground::current().is_none_or(|n| n == i.network)
    {
        w.starts.note_intent_run(host, &i.network, text(b, "agent").as_deref().filter(|a| a.starts_with("agt_")));
    }
    changed(w);
    Ok(())
}

/// What a report says, kept: its run started (and its agent), a note, or
/// done with its outcome.
fn took(db: &Db, i: &IntentRow, step: IntentStep, b: &Value) -> Result<(), String> {
    let now = now_ms() as i64;
    let e = |e: xenonet_store::StoreError| e.message;
    match step {
        IntentStep::Start => {
            // The target moved it to running before its run started; a
            // receiver moves it now. Either way it names its agent, unless
            // it ended meanwhile.
            db.move_intent(&i.id, &["made", "assigned"], "running", now).map_err(e)?;
            let running = db.intent(&i.id).map_err(e)?.is_some_and(|x| x.state == "running");
            if let (true, Some(a)) = (running, text(b, "agent")) {
                db.set_intent_agent(&i.id, &a).map_err(e)?;
            }
        }
        IntentStep::Note => {
            if let Some(t) = text(b, "text") {
                db.set_intent_note(&i.id, &clip(&t, NOTE_MAX)).map_err(e)?;
            }
        }
        IntentStep::Done => {
            let to = if b.get("state").and_then(Value::as_str) == Some("failed") { "failed" } else { "done" };
            // Nobody reads it ended with no outcome yet.
            let _turn = db.hold();
            if db.move_intent(&i.id, &["made", "assigned", "running"], to, now).map_err(e)? {
                if let Some(o) = text(b, "outcome") {
                    db.set_intent_outcome(&i.id, &clip(&o, OUTCOME_MAX)).map_err(e)?;
                }
            }
        }
        IntentStep::Cancel => {}
    }
    Ok(())
}

// ---------- working an intent here ----------

/// Works the intent `id` on a blocking thread, soon: what an assign does,
/// outside the transaction that applied it.
fn work_soon(w: &Runtime, id: &str) {
    let id = id.to_string();
    w.spawn_blocking(move |w| work(w, &id));
}

/// Works an intent given to this machine: decided under the delegation it
/// names, then a provider session started in a checkout of its project
/// the person confirmed here, delegated from the maker. A decision held
/// on stale governance leaves it assigned, for the next tick, and so does
/// a machine that can't start it now but could later (it's paused, or full,
/// or another run is in that folder).
pub fn work(w: &Runtime, id: &str) {
    if !w.intents.working.locked().insert(id.to_string()) {
        return;
    }
    // On the thread that works it, in the network the intent belongs to.
    let network = db(w).ok().and_then(|d| d.intent(id).ok().flatten()).map(|i| i.network);
    let outcome = match network {
        Some(n) => xenonet_net::ground::within(&n, || work_now(w, id)),
        None => Ok(()),
    };
    w.intents.working.locked().remove(id);
    // It is tried again on every tick, so why it waits is said once, until
    // it changes.
    let (now, before) = {
        let mut waiting = w.intents.waiting.locked();
        match &outcome {
            Err(Worked::Held(why)) => (Some(why.clone()), waiting.insert(id.to_string(), why.clone())),
            _ => (None, waiting.remove(id)),
        }
    };
    if now != before {
        if let Some(why) = now {
            w.log("info", "intent", &format!("{id} waits: {why}"));
        }
        changed(w);
    }
    match outcome {
        Ok(()) | Err(Worked::Held(_)) => {}
        Err(Worked::Failed(why)) => {
            w.log("warn", "intent", &format!("{id} wasn't started: {why}"));
            report_here(w, id, IntentStep::Done, &json!({ "state": "failed", "outcome": why }));
        }
    }
}

enum Worked {
    Held(String),
    Failed(String),
}

fn work_now(w: &Runtime, id: &str) -> Result<(), Worked> {
    let failed = Worked::Failed;
    let db = db(w).map_err(failed)?;
    let Some(i) = db.intent(id).map_err(|e| Worked::Failed(e.message))? else { return Ok(()) };
    let Some(here) = me(w) else { return Ok(()) };
    if i.state != "assigned" || i.worked_on() != Some(here.as_str()) {
        return Ok(());
    }
    // Decided under the delegation it names, from the maker's device.
    let g = ground::ground(w, None).ok_or_else(|| Worked::Held("this machine's governance isn't plugged in".into()))?;
    let (resource, act) = intend_of(&i).map_err(failed)?;
    let carried = Carried::parse(&serde_json::from_str(&i.authority).unwrap_or(Value::Null));
    let from = (i.machine != here).then_some(i.machine.as_str());
    let p = ground::person(w, &g, from, &carried, &resource, &act).map_err(failed)?;
    let request = if from.is_some() { ground::remote(&g, p, resource, act) } else { ground::local(&g, p, resource, act) };
    match ground::decide_with(&g, &request, None) {
        xenonet_authz::Decision::Allow(_) => {}
        d @ xenonet_authz::Decision::Hold(_) => return Err(Worked::Held(ground::why(&d))),
        d @ xenonet_authz::Decision::Refuse(_) => return Err(Worked::Failed(format!("{here} refused it: {}", ground::why(&d)))),
    }
    // A checkout of its project the person confirmed here.
    let project = xenonet_model::ids::ProjectId::parse(&i.project).map_err(|_| Worked::Failed(format!("{} isn't a project's id", i.project)))?;
    let project = db.resolve(&project).ok().flatten().unwrap_or(project);
    let folder = db
        .checkouts()
        .unwrap_or_default()
        .into_iter()
        .filter(|c| c.machine == xenonet_store::projects::LOCAL && c.project == project && c.confirmed && c.gone_at.is_none())
        .find_map(|c| c.path)
        .ok_or_else(|| Worked::Failed(format!("{here} has no checkout of {} you confirmed, so it starts nothing there", i.project)))?;
    let goal = Information::new(i.goal.clone());
    let _one = w.intents.starting.locked();
    if let Some(why) = crate::compose::runtime::starts::waits(w, from, xenonet_model::ids::YOU, &folder, &goal) {
        return Err(Worked::Held(why));
    }
    if !db.move_intent(id, &["assigned"], "running", now_ms() as i64).map_err(|e| Worked::Failed(e.message))? {
        return Ok(());
    }
    let request = xenonet_engine::delivery::starts::Request {
        folder: folder.clone(),
        app: i.app.clone(),
        mode: None,
        prompt: String::new(),
        delegate: true,
        confine: xenonet_engine::delivery::starts::ConfineAsk::Vendor(Vec::new()),
    };
    let start = crate::compose::runtime::starts::Apart {
        request,
        prompt: goal,
        intent: Some(Intended { id: i.id.clone(), delegation: i.delegation.clone(), from: from.map(str::to_string) }),
        defaulted: false,
    };
    let by = json!({ "kind": "you", "id": xenonet_model::ids::YOU, "title": "you" });
    let key = i.id.clone();
    let answer: crate::compose::runtime::starts::Answer = Arc::new(move |w: &Runtime, state: &str, a: Value| ran(w, &key, state, &a));
    match crate::compose::runtime::starts::run_here(w, &by, from, crate::compose::runtime::starts::Kind::You, xenonet_model::ids::YOU, &start, answer) {
        Ok(v) => {
            let agent = v.get("agent").and_then(Value::as_str).map(str::to_string);
            w.log("info", "intent", &format!("{id} runs here, for {}", from.unwrap_or("this machine")));
            report_here(w, id, IntentStep::Start, &json!({ "agent": agent }));
            // One cancelled, or past its time, while its run was being
            // started had no run to stop yet.
            if db.intent(id).ok().flatten().is_some_and(|i| matches!(i.state.as_str(), "cancelled" | "expired")) {
                stop_run(w, id);
            }
            Ok(())
        }
        Err(why) => match crate::compose::runtime::starts::no_room(w, from, xenonet_model::ids::YOU, &folder) {
            // Something else took the room meanwhile. No machine was told it
            // runs, so it waits here as it did.
            Some(later) => {
                db.move_intent(id, &["running"], "assigned", now_ms() as i64).map_err(|e| Worked::Failed(e.message))?;
                Err(Worked::Held(later))
            }
            None => Err(Worked::Failed(why)),
        },
    }
}

/// What the run started for an intent came to, when it ended before its
/// session said: done with its last words, or failed.
fn ran(w: &Runtime, id: &str, state: &str, a: &Value) {
    if state != "ended" {
        return;
    }
    let Ok(Some(i)) = db(w).and_then(|d| d.intent(id).map_err(|e| e.message)) else { return };
    if i.state != "running" {
        return;
    }
    let kind = a.get("outcome").and_then(Value::as_str).unwrap_or("silent");
    // A run a limit or a stop ended says so, not what it said last.
    let ended = a.get("limit").and_then(|_| text(a, "reason"));
    let words = ended.or_else(|| text(a, "last")).or_else(|| text(a, "reason")).unwrap_or_else(|| format!("its session ended ({kind}) without saying what came of it"));
    let state = if kind == "failed" { "failed" } else { "done" };
    report_here(w, id, IntentStep::Done, &json!({ "state": state, "outcome": words }));
}

/// A report on an intent worked here, kept and told to the network.
fn report_here(w: &Runtime, id: &str, step: IntentStep, body: &Value) {
    let Ok(db) = db(w) else { return };
    let Ok(Some(i)) = db.intent(id) else { return };
    // Told in the network the intent belongs to: the thread that reports
    // may be a run's, with no frame in hand.
    xenonet_net::ground::within(&i.network, || report_in_network(w, &db, &i, id, step, body));
}

fn report_in_network(w: &Runtime, db: &Db, i: &IntentRow, id: &str, step: IntentStep, body: &Value) {
    if let Err(why) = took(db, i, step, body) {
        w.log("warn", "intent", &format!("a report on {id} wasn't kept: {why}"));
        return;
    }
    let mut b = json!({ "schema": SCHEMA, "op": step.as_str(), "intent": id });
    for k in ["agent", "text", "state", "outcome"] {
        if let Some(v) = body.get(k).filter(|v| !v.is_null()) {
            b[k] = v.clone();
        }
    }
    if let Some(o) = b.get("outcome").and_then(Value::as_str).map(|o| clip(o, OUTCOME_MAX)) {
        b["outcome"] = json!(o);
    }
    if let Some(t) = b.get("text").and_then(Value::as_str).map(|t| clip(t, NOTE_MAX)) {
        b["text"] = json!(t);
    }
    // Kept here, but told to a network only while it is shown the project:
    // a note or an outcome is a word about it.
    if net(w).me().is_some() && shown_in(w, &i.network, &i.project) {
        send(w, To::All, Kind::Report, b);
    }
    changed(w);
}

/// Stops the run started for an intent, when one runs here.
fn stop_run(w: &Runtime, id: &str) {
    let Ok(Some(session)) = db(w).and_then(|d| d.intent_run(id).map_err(|e| e.message)) else { return };
    if let Some(r) = w.router.resume.as_ref() {
        if r.runner.stop(&session) {
            w.log("info", "intent", &format!("{id}'s run, {session}, was stopped"));
        }
    }
}

/// The intent a session started here works, and the delegation it names.
pub fn of_session(w: &Runtime, session: &str) -> Option<(String, String)> {
    w.store.0.db().delegated(session).ok().flatten().and_then(|d| d.intent)
}

// ---------- reports through this machine's door ----------

/// A note or the outcome of an intent worked here, from its session (the
/// MCP tools) or an actor whose grant names it: decided here, then kept
/// and told to the network.
pub fn report(w: &Runtime, by: Reporter, id: &str, step: &str, body: &Value) -> R<Value> {
    let step = match step {
        "note" => IntentStep::Note,
        "done" => IntentStep::Done,
        other => return Err(status(404, format!("{other} isn't a report on an intent: note or done"))),
    };
    let db = db(w).map_err(|e| status(500, e))?;
    let i = db.intent(id).map_err(|e| status(500, e.message))?.ok_or_else(|| status(404, format!("this machine holds no intent {id}")))?;
    let here = me(w).unwrap_or_default();
    if i.worked_on() != Some(here.as_str()) {
        return Err(status(409, format!("{id} is worked on {}: its reports are made there", i.worked_on().unwrap_or("no machine yet"))));
    }
    let g = ground::ground(w, None).ok_or_else(|| status(409, "this machine's governance isn't plugged in"))?;
    let (resource, act) = report_of(&i, step).map_err(|e| status(400, e))?;
    let (principal, token) = match by {
        Reporter::Session { id: session, attestation } => {
            // The session's agent, as this machine knows it: none for a
            // session it hasn't seen, which isn't the one working it.
            let agent = w.store.0.db().agent_known(&session).ok().flatten().ok_or_else(|| status(403, format!("{session} isn't the session working {id}")))?;
            let attestation = match attestation {
                xenonet_api::cores::door::Attestation::ProcessChecked => xenonet_authz::Attestation::ProcessChecked,
                xenonet_api::cores::door::Attestation::Unchecked => xenonet_authz::Attestation::Unchecked,
            };
            let agent = xenonet_authz::AgentId::new(agent.as_str()).map_err(|e| status(400, e.message))?;
            (Principal::Agent { id: agent, machine: g.facts.machine.clone(), attestation }, None)
        }
        Reporter::Actor { token } => {
            let t = xenonet_authz::Token::parse(&token, xenonet_authz::ACTOR_PREFIX, &g, g.facts.now).map_err(|e| status(403, e.message))?;
            let b = t.bearer().clone();
            (Principal::Actor { slug: b.slug, machine: b.machine }, Some(t))
        }
    };
    ground::judge_by(&g, &ground::local(&g, principal, resource, act), token.as_ref(), None).map_err(|why| status(403, why))?;
    let said = match step {
        IntentStep::Note => {
            let t = text(body, "text").ok_or_else(|| status(400, "a note says something: text"))?;
            json!({ "text": clip(&t, NOTE_MAX) })
        }
        _ => {
            let o = text(body, "outcome").ok_or_else(|| status(400, "say what came of it: outcome"))?;
            let failed = body.get("failed").and_then(Value::as_bool) == Some(true);
            json!({ "state": if failed { "failed" } else { "done" }, "outcome": clip(&o, OUTCOME_MAX) })
        }
    };
    report_here(w, id, step, &said);
    let kept = db.intent(id).map_err(|e| status(500, e.message))?.unwrap_or(i);
    Ok(json_of(&kept, Some(&here)))
}

// ---------- the timer ----------

/// On the network's tick: open intents past their time expire (a run here
/// stops), intents given to this machine that weren't started yet (a
/// decision held, no room for them, or a restart) are worked again, those whose run a
/// restart cut short fail, and a take or an assign of this machine's that a
/// stop kept out of its feed is sent.
pub fn tick(w: &Runtime) {
    let Ok(db) = db(w) else { return };
    let now = now_ms() as i64;
    // Each intent is looked after in the network it belongs to, as this
    // machine is named there.
    for i in db.intents_past(now).unwrap_or_default() {
        xenonet_net::ground::within(&i.network, || {
            let here = me(w);
            if db.move_intent(&i.id, &["made", "assigned", "running"], "expired", now).unwrap_or(false) {
                if here.is_some() && here.as_deref() == i.worked_on() {
                    stop_run(w, &i.id);
                }
                w.log("info", "intent", &format!("{} expired", i.id));
                changed(w);
            }
        });
    }
    let intents = db.intents().unwrap_or_default();
    w.intents.waiting.locked().retain(|id, _| intents.iter().any(|i| i.id == *id && i.state == "assigned"));
    for i in intents {
        xenonet_net::ground::within(&i.network, || {
            let Some(here) = me(w) else { return };
            // A project this machine no longer shares into the network the
            // intent belongs to isn't worked for it: the run is stopped and
            // the intent ends here. It tells the network nothing, since a
            // word about the intent would be a word about the project.
            if i.state == "running"
                && i.worked_on() == Some(here.as_str())
                && net(w).live_networks().iter().any(|n| n.network == i.network)
                && !shown_in(w, &i.network, &i.project)
                && db.move_intent(&i.id, &["running"], "cancelled", now).unwrap_or(false)
            {
                stop_run(w, &i.id);
                w.log("info", "intent", &format!("{} was stopped: {} isn't shared into its network any more", i.id, i.project));
                changed(w);
                return;
            }
            if i.state == "running" && i.worked_on() == Some(here.as_str()) {
                settle(w, &db, &i);
            }
            if i.state == "assigned" && i.worked_on() == Some(here.as_str()) && !w.intents.working.locked().contains(&i.id) {
                work_soon(w, &i.id);
            }
            // One this machine gave out, as its arbiter, with no word of it
            // in its feed: every other machine still holds it as made.
            if i.open() && i.state != "made" && i.arbiter == here && shown_in(w, &i.network, &i.project) && !told(&db, &i, "assign") {
                if let Some(target) = i.worked_on() {
                    send_assign(w, &i, target);
                }
            }
            // One for any machine not given out yet: a checkout confirmed
            // since may let this machine take it, and as its arbiter, a take
            // held may now be given it.
            if i.any() && i.state == "made" {
                offer(w, &db, &i.id);
                arbitrate(w, &db, &i.id);
            }
        });
    }
}

/// An intent worked here that was running when this XenoNet started, with no
/// run left to work it: failed, and the network told. A run that outlived
/// the restart may still say what came of it, so it is waited for. Never one
/// started since, whose own watcher hears its end.
fn settle(w: &Runtime, db: &Db, i: &IntentRow) {
    if !w.intents.left.locked().contains(&i.id) {
        return;
    }
    let session = db.intent_run(&i.id).ok().flatten();
    if session.is_some_and(|s| w.router.resume.as_ref().is_some_and(|r| r.runner.running(&s))) {
        return;
    }
    w.intents.left.locked().retain(|id| *id != i.id);
    w.log("warn", "intent", &format!("{} failed: XenoNet restarted while it ran", i.id));
    report_here(w, &i.id, IntentStep::Done, &json!({ "state": "failed", "outcome": "XenoNet restarted while it ran, and its run ended without saying what came of it" }));
}

/// The first prompt of an intent's run: whose intent it is, made where,
/// under which delegation, the delegation's rules, the goal, and how to
/// report.
pub fn framed(i: &Intended, goal: &str) -> String {
    let at = i.from.as_deref().map_or_else(|| "this machine's console".to_string(), |h| format!("{h}'s console"));
    format!(
        "[XenoNet] This is an intent your user made at {at} ({}), which runs here on their standing delegation {}; XenoNet here checked it.\n\n{}\n\n{goal}\n\n[XenoNet] Say how it goes with the xenonet MCP tool intent_note, and when it's done (or can't be), call intent_done with intent {} and what came of it.",
        i.id,
        i.delegation,
        xenonet_engine::delivery::starts::DELEGATED_RULES,
        i.id
    )
}

/// The Intents core, for the routes.
pub struct IntentsDriver(pub Arc<Runtime>);

impl xenonet_api::cores::Intents for IntentsDriver {
    fn list(&self) -> R<Value> {
        list(&self.0)
    }
    fn make(&self, body: Value, at_window: bool) -> R<Value> {
        make(&self.0, &body, at_window)
    }
    fn cancel(&self, id: &str, at_window: bool) -> R<Value> {
        cancel(&self.0, id, at_window)
    }
    fn report(&self, by: Reporter, id: &str, step: &str, body: Value) -> R<Value> {
        report(&self.0, by, id, step, &body)
    }
    fn confirmed(&self, project: &str) -> Result<(), String> {
        confirm_signed(&self.0, project)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row() -> IntentRow {
        IntentRow {
            id: String::new(),
            network: "net_0123456789abcdef0123456789abcdef".into(),
            person: "prs_a".into(),
            device: "xns1_d".into(),
            machine: "laptop".into(),
            delegation: "dlg_0123456789abcdef".into(),
            project: "prj_aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa".into(),
            app: "claude".into(),
            target: "desk".into(),
            goal: "fix the build".into(),
            until: 2_000,
            state: "made".into(),
            agent: None,
            note: None,
            outcome: None,
            nonce: b64(&[1; 16]),
            authority: "{}".into(),
            made_at: 1_000,
            ended_at: None,
            arbiter: "laptop".into(),
            assigned: None,
        }
    }

    #[test]
    fn an_intents_id_is_its_acts_hash_and_every_field_is_in_it() {
        let (r, a) = intend_of(&row()).unwrap();
        let id = id_of(&r, &a);
        assert!(id.starts_with("int_"), "{id}");
        let changed: [fn(&mut IntentRow); 10] = [
            |i| i.goal.push('!'),
            |i| i.project = "prj_bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb".into(),
            |i| i.app = "codex".into(),
            |i| i.delegation = "dlg_fedcba9876543210".into(),
            |i| i.until += 1,
            |i| i.network = "net_fedcba9876543210fedcba9876543210".into(),
            |i| i.nonce = b64(&[2; 16]),
            |i| i.target = "studio".into(),
            |i| i.target = ANY.into(),
            |i| i.arbiter = "desk".into(),
        ];
        for change in changed {
            let mut i = row();
            change(&mut i);
            let (r, a) = intend_of(&i).unwrap();
            assert_ne!(id_of(&r, &a), id);
        }
        // What isn't signed doesn't change it: its state, its words after.
        let (r, a) = intend_of(&IntentRow { state: "running".into(), note: Some("x".into()), ..row() }).unwrap();
        assert_eq!(id_of(&r, &a), id);
    }

    #[test]
    fn an_intents_run_is_told_whose_it_is_and_how_to_report() {
        let i = Intended { id: "int_a".into(), delegation: "dlg_a".into(), from: Some("laptop".into()) };
        let t = framed(&i, "fix the build");
        assert!(t.starts_with("[XenoNet] This is an intent your user made at laptop's console (int_a), which runs here on their standing delegation dlg_a"), "{t}");
        assert!(t.contains("\n\nfix the build\n\n") && t.contains("intent_done with intent int_a"), "{t}");
    }
}
