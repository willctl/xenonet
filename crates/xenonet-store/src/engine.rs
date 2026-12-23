//! What the engine remembers, in the store: messages between agents (and
//! which of their recipients have seen them), the files agents have
//! claimed, what each says it's doing, when XenoNet last heard from each
//! agent directly, and which process holds each agent's session (pins).
//! Actors keep their rows, events and targets here too, with
//! registrations waiting for you and revoked tokens, and remote actors'
//! connections and grants, with the bounded log of what they read. The
//! network keeps other machines' presence and claims, and handoffs. One
//! writer, the service; agents and actors never touch the file.
//!
//! Every call binds and reads as `sql` does: ids and texts as text, times
//! and counts as numbers (REALs), a record (a message, an actor's row, an
//! event) as a JSON object whose fields are bound as `sql::Bind::scalar`
//! takes them. Every call answers rows; `row_json` reads one as the engine
//! does, with every integer a number.

use crate::projects::LOCAL;
use crate::sql::{self, Bind, Cell, Changes, Result, Row, SqlError};
use crate::Db;
use serde_json::{json, Value};
use std::sync::Arc;
use xenonet_model::ids::YOU;

const DAY_MS: f64 = 24.0 * 3600e3;
const WEEK_MS: f64 = 7.0 * DAY_MS;
/// Events kept for an actor, whatever their age; the oldest go first.
pub const ACTOR_EVENTS_KEPT: f64 = 10000.0;
/// Remote reads logged (assistant_audit), for a week and at most this
/// many, the oldest going first.
pub const AUDIT_KEPT: f64 = 20000.0;

fn you_slug() -> &'static str {
    &YOU["actor:".len()..]
}

/// The engine's tables. They aren't STRICT: a number binds as a REAL, and
/// a column's affinity decides what's kept (`sql`), as the engine's
/// answers have always been read. Columns are in the order the answers
/// list them (`SELECT *`).
pub(crate) const TABLES: &[&str] = &[
    // Messages, and their deliveries: `scope` is the repo a message to
    // everyone working there went to, `envelope` how XenoNet knows who
    // sent it, `host` and `mid` where it came from and its id across the
    // network; a delivery's `host` is the machine its agent is on, with
    // the receipt it sent and the frame that carries it.
    "CREATE TABLE messages (
        id INTEGER PRIMARY KEY, sender TEXT NOT NULL, target TEXT NOT NULL,
        body TEXT NOT NULL, reply_to INTEGER, created_at INTEGER NOT NULL,
        scope TEXT, envelope TEXT, host TEXT, mid TEXT)",
    "CREATE INDEX messages_by_mid ON messages (mid) WHERE mid IS NOT NULL",
    "CREATE TABLE deliveries (
        message_id INTEGER NOT NULL, agent TEXT NOT NULL, seen_at INTEGER,
        host TEXT, receipt TEXT, receipt_at INTEGER, frame TEXT,
        PRIMARY KEY (message_id, agent))",
    "CREATE INDEX deliveries_unseen ON deliveries (agent, seen_at)",
    // Claims: a path (or folder, or glob) inside a project, made through
    // the checkout it was in, by an agent of the machine that authored it
    // (`author`, its signing key's id; `host`, another machine's name,
    // NULL for this machine's own). This machine's own keep the pattern as
    // the agent wrote it and the checkout it was mapped through.
    "CREATE TABLE claims (
        id INTEGER PRIMARY KEY, project TEXT NOT NULL, path TEXT NOT NULL,
        agent TEXT NOT NULL, author TEXT NOT NULL, host TEXT, checkout TEXT,
        pattern TEXT, branch TEXT, note TEXT,
        created_at INTEGER NOT NULL, expires_at INTEGER NOT NULL)",
    "CREATE INDEX claims_by_project ON claims (project, expires_at)",
    "CREATE TABLE focus (agent TEXT PRIMARY KEY, text TEXT NOT NULL, at INTEGER NOT NULL)",
    // The process (pid and start time) holding each session.
    "CREATE TABLE pins (
        agent TEXT NOT NULL, pid INTEGER NOT NULL, start INTEGER NOT NULL,
        sure INTEGER NOT NULL, at INTEGER NOT NULL, PRIMARY KEY (agent, pid, start))",
    // Actors: one grant each, a Biscuit minted here, kept by its
    // revocation id (never the token) with the capability words it was
    // minted for; its scopes in grant_scopes, keyed by the same id; every
    // token taken back in revoked.
    "CREATE TABLE actors (
        slug TEXT PRIMARY KEY, kind TEXT NOT NULL, name TEXT NOT NULL,
        product TEXT, via TEXT NOT NULL,
        heartbeat_ms INTEGER, identity TEXT,
        token_id TEXT UNIQUE, token_rights TEXT, token_at INTEGER,
        gateway_id TEXT UNIQUE, gateway_at INTEGER,
        enabled INTEGER NOT NULL DEFAULT 1,
        created_at INTEGER NOT NULL, allowed_at INTEGER, last_seen INTEGER,
        presence TEXT NOT NULL DEFAULT 'unknown', presence_at INTEGER,
        status TEXT, status_at INTEGER,
        seq INTEGER NOT NULL DEFAULT 0)",
    "CREATE TABLE actor_requests (
        id TEXT PRIMARY KEY, slug TEXT NOT NULL, ask TEXT NOT NULL,
        token_id TEXT NOT NULL UNIQUE, asker TEXT,
        created_at INTEGER NOT NULL, expires_at INTEGER NOT NULL,
        decision TEXT, decided_at INTEGER)",
    "CREATE TABLE actor_events (
        id TEXT PRIMARY KEY, actor TEXT NOT NULL, at INTEGER NOT NULL,
        kind TEXT NOT NULL, target TEXT, detail TEXT, via TEXT NOT NULL,
        facts TEXT, ref TEXT)",
    "CREATE INDEX actor_events_by_actor ON actor_events (actor, at)",
    "CREATE INDEX actor_events_by_time ON actor_events (at)",
    "CREATE INDEX actor_events_by_ref ON actor_events (actor, ref) WHERE ref IS NOT NULL",
    "CREATE TABLE actor_targets (
        actor TEXT NOT NULL, target TEXT NOT NULL, relation TEXT NOT NULL,
        since INTEGER NOT NULL, last_at INTEGER NOT NULL,
        PRIMARY KEY (actor, target, relation))",
    "CREATE TABLE revoked (
        id TEXT PRIMARY KEY, actor TEXT NOT NULL, reason TEXT NOT NULL,
        at INTEGER NOT NULL)",
    // The projects an actor's grant may claim in, by its token's first
    // revocation id: prj_ ids, resolved from its sessions scope when the
    // person set it, through checkouts the person confirmed.
    "CREATE TABLE grant_projects (
        token TEXT NOT NULL, project TEXT NOT NULL, PRIMARY KEY (token, project))",
    "CREATE TABLE grant_scopes (
        token TEXT PRIMARY KEY, actor TEXT NOT NULL,
        sessions TEXT, projects TEXT, identities TEXT, intents TEXT,
        at INTEGER NOT NULL, until INTEGER, allows TEXT)",
    // Remote actors' connections, grants, account links and refs, and the
    // log of what they read.
    "CREATE TABLE actor_connections (
        connection_id TEXT PRIMARY KEY,
        actor_slug TEXT NOT NULL REFERENCES actors (slug) ON DELETE CASCADE,
        adapter_id TEXT NOT NULL, provider TEXT NOT NULL,
        transport_kind TEXT NOT NULL, transport_binding TEXT,
        label TEXT NOT NULL, device_alias TEXT,
        audience_description TEXT NOT NULL, audience_verification TEXT NOT NULL,
        audience_scope TEXT NOT NULL,
        state TEXT NOT NULL DEFAULT 'active',
        created_at INTEGER NOT NULL, last_used_at INTEGER, revoked_at INTEGER)",
    "CREATE INDEX actor_connections_by_actor ON actor_connections (actor_slug)",
    "CREATE TABLE actor_grants (
        grant_id TEXT PRIMARY KEY,
        connection_id TEXT NOT NULL REFERENCES actor_connections (connection_id) ON DELETE CASCADE,
        device_id TEXT NOT NULL, permissions TEXT NOT NULL,
        field_policy TEXT NOT NULL, data_mode TEXT NOT NULL, lookback_ms INTEGER NOT NULL,
        revision INTEGER NOT NULL DEFAULT 1, token_id TEXT NOT NULL UNIQUE,
        created_at INTEGER NOT NULL, expires_at INTEGER NOT NULL,
        revoked_at INTEGER, revoked_reason TEXT, last_used_at INTEGER)",
    "CREATE INDEX actor_grants_by_connection ON actor_grants (connection_id)",
    "CREATE TABLE actor_account_links (
        link_id TEXT PRIMARY KEY,
        actor_slug TEXT NOT NULL REFERENCES actors (slug) ON DELETE CASCADE,
        identity_id TEXT, issuer TEXT, provider TEXT NOT NULL, workspace TEXT,
        proof_status TEXT NOT NULL, proof_method TEXT, subject_binding TEXT,
        checked_at INTEGER, expires_at INTEGER, created_at INTEGER NOT NULL)",
    "CREATE INDEX actor_account_links_by_actor ON actor_account_links (actor_slug)",
    "CREATE TABLE actor_external_refs (
        external_ref_id TEXT PRIMARY KEY,
        actor_slug TEXT NOT NULL REFERENCES actors (slug) ON DELETE CASCADE,
        adapter_id TEXT NOT NULL, issuer TEXT NOT NULL, account_binding TEXT NOT NULL,
        external_actor_id TEXT NOT NULL, verified_at INTEGER NOT NULL,
        UNIQUE (adapter_id, issuer, account_binding, external_actor_id))",
    "CREATE TABLE assistant_meta (key TEXT PRIMARY KEY, value TEXT NOT NULL)",
    "CREATE TABLE assistant_audit (
        id INTEGER PRIMARY KEY, at INTEGER NOT NULL, kind TEXT NOT NULL,
        request_id TEXT, grant_id TEXT, grant_revision INTEGER, actor TEXT,
        connection_id TEXT, operation TEXT NOT NULL, result TEXT NOT NULL,
        latency_ms INTEGER, bytes INTEGER, projects INTEGER)",
    "CREATE INDEX assistant_audit_by_time ON assistant_audit (at)",
    // The network across machines (docs/design/network.md): the latest
    // presence of each other host, and handoffs.
    "CREATE TABLE net_presence (
        host TEXT PRIMARY KEY, counter INTEGER NOT NULL, at INTEGER NOT NULL,
        you INTEGER NOT NULL DEFAULT 0, roster TEXT, agents TEXT NOT NULL)",
    "CREATE TABLE handoffs (
        id TEXT PRIMARY KEY, host TEXT, maker TEXT NOT NULL,
        to_agent TEXT, to_repo TEXT, to_scope TEXT, to_host TEXT,
        goal TEXT, done TEXT, next TEXT, files TEXT NOT NULL,
        branch TEXT, commit_sha TEXT,
        state TEXT NOT NULL DEFAULT 'open', taken_by TEXT, taken_at INTEGER,
        asked_by TEXT, created_at INTEGER NOT NULL, expires_at INTEGER NOT NULL)",
];

/// A presence as it's read: one that ended (`end_net_presence`) lists no
/// agent.
const NET_PRESENCE: &str = "host, counter, at, you, roster, iif(agents LIKE '[%', agents, '[]') AS agents";

/// Indexes made as a store opens, and no part of the schema's hash: they
/// change what a read costs, never what it answers, so a store made before
/// one keeps its version.
pub(crate) const INDEXES: &[&str] = &[
    // Every hook that takes mail asks what was said to its repo lately.
    "CREATE INDEX IF NOT EXISTS messages_by_scope ON messages (scope, created_at) WHERE scope IS NOT NULL",
];

const MISSED: &str = "SELECT * FROM messages m WHERE scope = ? AND created_at >= ? AND sender <> ?
    AND NOT EXISTS (SELECT 1 FROM deliveries d WHERE d.message_id = m.id AND d.agent = ?) ORDER BY id";

// The contacts, as the engine has always read them, from the agents
// heard from directly.
const CONTACT: &str =
    "SELECT app || ':' || vendor_id AS agent, app, cwd, via, last_seen AS at, ended_at, pid, id FROM agents WHERE machine = ? AND via IS NOT NULL AND vendor_id IS NOT NULL";

/// How long a revoked token is remembered: past the year its root lasts.
const REVOKED_KEPT_MS: f64 = 400.0 * DAY_MS;

// The columns of an actor's row that the actors write, and their values
// when they leave one out.
fn actor_defaults() -> Vec<(&'static str, Value)> {
    vec![
        ("slug", Value::Null),
        ("kind", Value::Null),
        ("name", Value::Null),
        ("product", Value::Null),
        ("via", json!("[]")),
        ("heartbeat_ms", Value::Null),
        ("identity", Value::Null),
        ("enabled", json!(1.0)),
        ("created_at", Value::Null),
        ("allowed_at", Value::Null),
        ("last_seen", Value::Null),
        ("presence", json!("unknown")),
        ("presence_at", Value::Null),
        ("status", Value::Null),
        ("status_at", Value::Null),
        ("seq", json!(0.0)),
    ]
}

fn n(x: f64) -> Bind {
    Bind::Real(x)
}

/// A record's field, bound as `Bind::scalar` takes it, for parameter `at`
/// (from 1): one left out, or one that isn't a scalar, can't be bound.
fn field(record: &Value, k: &str, at: usize) -> Result<Bind> {
    record.get(k).and_then(Bind::scalar).ok_or_else(|| sql::unbindable(at))
}

/// The same, with a field left out bound as NULL.
fn field_or_null(record: &Value, k: &str, at: usize) -> Result<Bind> {
    match record.get(k) {
        None => Ok(Bind::Null),
        Some(v) => Bind::scalar(v).ok_or_else(|| sql::unbindable(at)),
    }
}

/// A record's fields, for its statement's named parameters.
fn record(v: &Value) -> serde_json::Map<String, Value> {
    v.as_object().cloned().unwrap_or_default()
}

/// The ids a message goes to: a list's items, or a text's characters.
fn recipients(v: Option<&Value>) -> Result<Vec<Value>> {
    match v {
        Some(Value::Array(a)) => Ok(a.clone()),
        Some(Value::String(s)) => Ok(s.chars().map(|c| Value::String(c.to_string())).collect()),
        _ => Err(SqlError::Other("that isn't a list".into())),
    }
}

fn num(c: &Cell) -> Bind {
    c.as_f64().map_or(Bind::Null, Bind::Real)
}

/// A cell as the engine reads it: every integer a number.
fn cell_json(c: &Cell) -> Value {
    match c {
        Cell::Int(i) => xenonet_text::json::number(*i as f64),
        Cell::Real(f) => xenonet_text::json::number(*f),
        Cell::Text(s) => Value::String(s.clone()),
        Cell::Null => Value::Null,
        Cell::Blob(b) => Value::Object(b.iter().enumerate().map(|(i, x)| (i.to_string(), Value::from(*x))).collect()),
    }
}

/// A row as a JSON object, in its columns' order.
pub fn row_json(r: &Row) -> Value {
    Value::Object(r.0.iter().map(|(k, c)| (k.clone(), cell_json(c))).collect())
}

/// What hears of each token revoked, by its revocation id (hex).
pub type OnRevoke = Arc<dyn Fn(&str) + Send + Sync>;

/// The engine's tables in the store.
pub struct EngineStore {
    db: Arc<Db>,
    // Told as a revocation is written: what a grant keeps open (an actor's
    // forwards) ends with it. Told even when the write's transaction rolls
    // back later, which only closes what can be opened again.
    on_revoke: std::sync::RwLock<Vec<OnRevoke>>,
}

impl EngineStore {
    /// The engine's side of `db`, pruned.
    pub fn new(db: Arc<Db>, now: f64) -> std::result::Result<Self, String> {
        let store = EngineStore { db, on_revoke: std::sync::RwLock::default() };
        store.prune(now).map_err(|e| e.to_string())?;
        Ok(store)
    }

    /// One on a store in memory of its own, for tests.
    pub fn memory(now: f64) -> std::result::Result<Self, String> {
        EngineStore::new(Arc::new(Db::memory().map_err(|e| e.message)?), now)
    }

    /// The store the tables are in.
    pub fn db(&self) -> &Arc<Db> {
        &self.db
    }

    fn run(&self, q: &str, args: &[Bind]) -> Result<Changes> {
        self.db.with_conn(|c| sql::run(c, q, args))
    }
    fn run_record(&self, q: &str, record: &serde_json::Map<String, Value>) -> Result<Changes> {
        self.db.with_conn(|c| sql::run_record(c, q, record))
    }
    fn get(&self, q: &str, args: &[Bind]) -> Result<Option<Row>> {
        self.db.with_conn(|c| sql::get(c, q, args))
    }
    fn all(&self, q: &str, args: &[Bind]) -> Result<Vec<Row>> {
        self.db.with_conn(|c| sql::all(c, q, args))
    }

    /// `f` in a transaction of its own, unless this thread has one open
    /// already (`Db::transaction`).
    pub fn transaction<T, E: From<SqlError>>(&self, f: impl FnOnce() -> std::result::Result<T, E>) -> std::result::Result<T, E> {
        self.db.transaction(f)
    }

    pub fn in_transaction(&self) -> bool {
        self.db.in_transaction()
    }
    /// A transaction that spans the caller's own calls (`Db::begin`).
    pub fn begin(&self) -> Result<()> {
        self.db.begin()
    }
    pub fn commit(&self) -> Result<()> {
        self.db.commit()
    }
    pub fn rollback(&self) {
        self.db.rollback();
    }

    /// What's kept, at start and every hour: messages and pins for a week,
    /// claims (this machine's and other hosts') until they expire. Actors'
    /// events for a week and at most ACTOR_EVENTS_KEPT each, their targets
    /// for a week after they were last touched, registrations a day,
    /// revoked tokens a week; the person at the console's events, targets
    /// and status for a day; handoffs a week past theirs.
    pub fn prune(&self, now: f64) -> Result<()> {
        self.transaction(|| {
            self.run("DELETE FROM deliveries WHERE message_id IN (SELECT id FROM messages WHERE created_at < ?)", &[n(now - WEEK_MS)])?;
            self.run("DELETE FROM messages WHERE created_at < ?", &[n(now - WEEK_MS)])?;
            self.run("DELETE FROM claims WHERE expires_at < ?", &[n(now)])?;
            self.run("DELETE FROM pins WHERE at < ?", &[n(now - WEEK_MS)])?;
            self.run("DELETE FROM actor_events WHERE at < ? OR (actor = ? AND at < ?)", &[n(now - WEEK_MS), YOU.into(), n(now - DAY_MS)])?;
            for r in self.all("SELECT actor FROM actor_events GROUP BY actor HAVING count(*) > ?", &[n(ACTOR_EVENTS_KEPT)])? {
                let actor = r.get("actor").bind();
                if let Some(last) =
                    self.get("SELECT at, rowid FROM actor_events WHERE actor = ? ORDER BY at DESC, rowid DESC LIMIT 1 OFFSET ?", &[actor.clone(), n(ACTOR_EVENTS_KEPT - 1.0)])?
                {
                    self.run(
                        "DELETE FROM actor_events WHERE actor = ? AND (at < ? OR (at = ? AND rowid < ?))",
                        &[actor, num(last.get("at")), num(last.get("at")), num(last.get("rowid"))],
                    )?;
                }
            }
            self.run("DELETE FROM actor_targets WHERE last_at < ? OR (actor = ? AND last_at < ?)", &[n(now - WEEK_MS), YOU.into(), n(now - DAY_MS)])?;
            self.run("DELETE FROM actor_requests WHERE created_at < ?", &[n(now - DAY_MS)])?;
            // A revocation is kept as long as the token it takes back could
            // still verify: a token never outlives its root's year.
            self.run("DELETE FROM revoked WHERE at < ?", &[n(now - REVOKED_KEPT_MS)])?;
            self.run("UPDATE actors SET status = NULL, status_at = NULL WHERE slug = ? AND status_at < ?", &[you_slug().into(), n(now - DAY_MS)])?;
            self.run("DELETE FROM handoffs WHERE expires_at < ?", &[n(now - WEEK_MS)])?;
            self.prune_audit(now)
        })
    }

    // ---------- the network (step 8) ----------
    //
    // Only the binary calls these, and only while this machine is in a
    // network, except handoffs, which work on one machine too.

    /// Another host's presence: its row, or None.
    pub fn net_presence(&self, host: &str) -> Result<Option<Row>> {
        self.get(&format!("SELECT {NET_PRESENCE} FROM net_presence WHERE host = ?"), &[host.into()])
    }
    /// Every other host's latest presence, by host.
    pub fn net_presences(&self) -> Result<Vec<Row>> {
        self.all(&format!("SELECT {NET_PRESENCE} FROM net_presence ORDER BY host"), &[])
    }
    /// A host's presence, kept in place of the one before it. `agents` is
    /// the JSON of its agents, merged already. One it listed and now doesn't,
    /// or says has ended, is marked ended until it's listed at work again,
    /// for its claims (`claims_in`); one it never listed, which a network
    /// not shown everything doesn't hear of, isn't.
    pub fn set_net_presence(&self, host: &str, counter: f64, at: f64, you: bool, roster: &str, agents: &str) -> Result<()> {
        self.transaction(|| {
            const AT_WORK: &str = "SELECT json_extract(value, '$.id') FROM json_each(?) WHERE json_extract(value, '$.state') IS NOT 'ended'";
            const LISTED: &str = "SELECT json_extract(value, '$.id') FROM json_each(?) UNION ALL SELECT json_extract(value, '$.id') FROM net_presence, json_each(net_presence.agents, iif(net_presence.agents LIKE '[%', '$', '$.away')) WHERE net_presence.host = ?";
            self.run(&format!("UPDATE agents SET ended_at = NULL WHERE ended_at IS NOT NULL AND id IN ({AT_WORK})"), &[agents.into()])?;
            self.run(&format!("UPDATE agents SET ended_at = ? WHERE ended_at IS NULL AND id IN ({LISTED}) AND id NOT IN ({AT_WORK})"), &[n(at), agents.into(), host.into(), agents.into()])?;
            self.run(
                "INSERT INTO net_presence (host, counter, at, you, roster, agents) VALUES (?, ?, ?, ?, ?, ?) ON CONFLICT(host) DO UPDATE SET counter = excluded.counter, at = excluded.at, you = excluded.you, roster = excluded.roster, agents = excluded.agents",
                &[host.into(), n(counter), n(at), n(if you { 1.0 } else { 0.0 }), roster.into(), agents.into()],
            )?;
            Ok(())
        })
    }
    /// A host's presence over because nothing connects to it any more, not
    /// because it said so: it lists no agent now, and is taken again at any
    /// counter. Its agents may well be at work, so none is marked ended and
    /// their claims stay. What it listed is kept as `{ "away": [...] }`, for
    /// `set_net_presence` to end those it lists no more once it's back.
    pub fn end_net_presence(&self, host: &str, at: f64) -> Result<()> {
        self.run(
            "UPDATE net_presence SET counter = 0, at = ?, you = 0, roster = '', agents = iif(agents LIKE '[%', json_object('away', json(agents)), agents) WHERE host = ?",
            &[n(at), host.into()],
        )?;
        Ok(())
    }
    /// A host removed from the network: its presence, its claims and the
    /// handoffs it made that wait.
    pub fn drop_net_host(&self, host: &str) -> Result<()> {
        let h = host.into();
        self.transaction(|| {
            self.run("DELETE FROM net_presence WHERE host = ?", std::slice::from_ref(&h))?;
            self.run("DELETE FROM claims WHERE host = ?", std::slice::from_ref(&h))?;
            self.run("DELETE FROM handoffs WHERE host = ? AND state = 'open'", std::slice::from_ref(&h))?;
            Ok(())
        })
    }

    /// Where a message came from (null: made here) and its id across the
    /// network.
    pub fn set_message_net(&self, id: f64, host: Option<&str>, mid: &str) -> Result<()> {
        self.run("UPDATE messages SET host = ?, mid = ? WHERE id = ?", &[host.into(), mid.into(), n(id)])?;
        Ok(())
    }
    /// A message by its id across the network: one made here (`host`
    /// None), or one that came from `host`.
    pub fn message_by_mid(&self, mid: &str, host: Option<&str>) -> Result<Option<Row>> {
        match host {
            None => self.get("SELECT * FROM messages WHERE mid = ? AND host IS NULL ORDER BY id LIMIT 1", &[mid.into()]),
            Some(h) => self.get("SELECT * FROM messages WHERE mid = ? AND host = ? ORDER BY id LIMIT 1", &[mid.into(), h.into()]),
        }
    }
    /// A message's delivery to an agent on another host, with the frame
    /// that carries it, which waits for its stored receipt.
    pub fn set_delivery_net(&self, id: f64, agent: &str, host: &str, frame: &str) -> Result<()> {
        self.run("UPDATE deliveries SET host = ?, frame = ? WHERE message_id = ? AND agent = ?", &[host.into(), frame.into(), n(id), agent.into()])?;
        Ok(())
    }
    pub fn delivery(&self, id: f64, agent: &str) -> Result<Option<Row>> {
        self.get("SELECT * FROM deliveries WHERE message_id = ? AND agent = ?", &[n(id), agent.into()])
    }
    /// What the other host said of a delivery. A receipt never goes back
    /// to an earlier state, and seen marks it seen.
    pub fn set_receipt(&self, id: f64, agent: &str, state: &str, at: f64) -> Result<bool> {
        // unread is this host's own word for one stored there that no one
        // read in the outbox's week; a later delivered or seen still counts.
        let rank = |s: &str| match s {
            "stored" => 1,
            "held" => 2,
            "unread" => 3,
            "delivered" => 4,
            "seen" => 5,
            "refused" => 6,
            _ => 0,
        };
        let Some(had) = self.delivery(id, agent)? else { return Ok(false) };
        if rank(had.text("receipt").unwrap_or("")) >= rank(state) {
            return Ok(false);
        }
        self.run("UPDATE deliveries SET receipt = ?, receipt_at = ? WHERE message_id = ? AND agent = ?", &[state.into(), n(at), n(id), agent.into()])?;
        if state == "seen" {
            self.run("UPDATE deliveries SET seen_at = COALESCE(seen_at, ?) WHERE message_id = ? AND agent = ?", &[n(at), n(id), agent.into()])?;
        }
        Ok(true)
    }
    /// What waits for a stored receipt: deliveries to other hosts since
    /// `since`, oldest first, with their frames.
    pub fn outbox(&self, since: f64) -> Result<Vec<Row>> {
        self.all(
            "SELECT d.message_id, d.agent, d.host, d.frame FROM deliveries d JOIN messages m ON m.id = d.message_id WHERE d.host IS NOT NULL AND d.receipt IS NULL AND d.frame IS NOT NULL AND m.created_at >= ? ORDER BY d.message_id",
            &[n(since)],
        )
    }
    /// Deliveries to other hosts that were stored there (or held) for a
    /// message made before `before`, and not read since: now unread, at
    /// `at`. The ones that changed, with their message's id, agent and host.
    pub fn unread_since(&self, before: f64, at: f64) -> Result<Vec<Row>> {
        let rows = self.all(
            "SELECT d.message_id, d.agent, d.host FROM deliveries d JOIN messages m ON m.id = d.message_id WHERE d.host IS NOT NULL AND d.receipt IN ('stored', 'held') AND m.created_at < ? ORDER BY d.message_id",
            &[n(before)],
        )?;
        for r in &rows {
            let (Some(id), Some(agent)) = (r.num("message_id"), r.text("agent")) else { continue };
            self.run("UPDATE deliveries SET receipt = 'unread', receipt_at = ? WHERE message_id = ? AND agent = ?", &[n(at), n(id), agent.into()])?;
        }
        Ok(rows)
    }
    /// Each delivery of a message with its host and receipt, for the
    /// console.
    pub fn net_deliveries(&self, id: f64) -> Result<Vec<Row>> {
        self.all("SELECT agent, seen_at, host, receipt FROM deliveries WHERE message_id = ?", &[n(id)])
    }

    /// A handoff, made here (`host` null) or by another host: a record
    /// with its columns' names.
    pub fn add_handoff(&self, h: &Value) -> Result<bool> {
        let cols = ["id", "host", "maker", "to_agent", "to_repo", "to_scope", "to_host", "goal", "done", "next", "files", "branch", "commit_sha", "created_at", "expires_at"];
        let mut args = Vec::with_capacity(cols.len());
        for (i, k) in cols.into_iter().enumerate() {
            args.push(match (k, h.get(k)) {
                ("files", None) => Bind::from("[]"),
                _ => field_or_null(h, k, i + 1)?,
            });
        }
        Ok(self
            .run(
                "INSERT OR IGNORE INTO handoffs (id, host, maker, to_agent, to_repo, to_scope, to_host, goal, done, next, files, branch, commit_sha, state, created_at, expires_at) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 'open', ?, ?)",
                &args,
            )?
            .changes
            > 0)
    }
    pub fn handoff(&self, id: &str) -> Result<Option<Row>> {
        self.get("SELECT * FROM handoffs WHERE id = ?", &[id.into()])
    }
    /// The handoffs no one has taken that haven't lapsed.
    /// How many handoffs made on `host` are open here.
    pub fn open_handoffs_from(&self, host: &str, now: f64) -> Result<f64> {
        Ok(self.get("SELECT COUNT(*) AS n FROM handoffs WHERE host = ? AND state = 'open' AND expires_at > ?", &[host.into(), n(now)])?.and_then(|r| r.num("n")).unwrap_or(0.0))
    }
    pub fn open_handoffs(&self, now: f64) -> Result<Vec<Row>> {
        self.all("SELECT * FROM handoffs WHERE state = 'open' AND expires_at > ? ORDER BY created_at", &[n(now)])
    }
    /// Handoffs no one took in time.
    pub fn lapsing_handoffs(&self, now: f64) -> Result<Vec<Row>> {
        self.all("SELECT * FROM handoffs WHERE state = 'open' AND expires_at <= ? ORDER BY created_at", &[n(now)])
    }
    /// Taken by `by`, if it's still open: whether this was the take.
    pub fn take_handoff(&self, id: &str, by: &str, at: f64) -> Result<bool> {
        Ok(self.run("UPDATE handoffs SET state = 'taken', taken_by = ?, taken_at = ? WHERE id = ? AND state = 'open'", &[by.into(), n(at), id.into()])?.changes > 0)
    }
    /// What the making host decided, on another host's copy.
    pub fn settle_handoff(&self, id: &str, state: &str, by: Option<&str>, at: f64) -> Result<()> {
        self.run("UPDATE handoffs SET state = ?, taken_by = COALESCE(?, taken_by), taken_at = ? WHERE id = ?", &[state.into(), by.into(), n(at), id.into()])?;
        Ok(())
    }
    /// A session here asked the making host for it: one more that hears its
    /// answer. `asked_by` is the JSON list of them.
    pub fn ask_handoff(&self, id: &str, by: &str) -> Result<()> {
        let mut askers = self.askers(id)?;
        if !askers.iter().any(|a| a == by) {
            askers.push(by.to_string());
            self.run("UPDATE handoffs SET asked_by = ? WHERE id = ?", &[json!(askers).to_string().into(), id.into()])?;
        }
        Ok(())
    }
    fn askers(&self, id: &str) -> Result<Vec<String>> {
        Ok(self.handoff(id)?.and_then(|r| serde_json::from_str(r.text("asked_by")?).ok()).unwrap_or_default())
    }
    /// The sessions here that wait for the making host's answer, which now
    /// has come: each hears it once.
    pub fn answer_askers(&self, id: &str) -> Result<Vec<String>> {
        let askers = self.askers(id)?;
        self.run("UPDATE handoffs SET asked_by = NULL WHERE id = ?", &[id.into()])?;
        Ok(askers)
    }

    /// The remote reads logged: a week of them, and at most AUDIT_KEPT.
    pub fn prune_audit(&self, now: f64) -> Result<()> {
        self.run("DELETE FROM assistant_audit WHERE at < ?", &[n(now - WEEK_MS)])?;
        if let Some(last) = self.get("SELECT id FROM assistant_audit ORDER BY id DESC LIMIT 1 OFFSET ?", &[n(AUDIT_KEPT - 1.0)])? {
            self.run("DELETE FROM assistant_audit WHERE id < ?", &[num(last.get("id"))])?;
        }
        Ok(())
    }

    // ---------- contacts: agents heard from directly (xenonet-store's agents) ----------

    /// An agent heard from directly: `contact` is `{ app, cwd, via, pid }`,
    /// cwd and pid left as they were when it hasn't them. Its agent row is
    /// made the first time (`agents`), a started session's pending row
    /// taken over by its process.
    pub fn touch(&self, agent: &str, contact: &Value, now: f64) -> Result<()> {
        // The app is the session's own, its id's first part; a contact
        // names it too.
        field(contact, "app", 2)?;
        let (cwd, via, pid) = (field_or_null(contact, "cwd", 3)?, field(contact, "via", 4)?, field_or_null(contact, "pid", 6)?);
        let started = match &pid {
            Bind::Real(p) => Some(*p as i64),
            _ => None,
        };
        let id = self.db.agent_of(agent, started, now as i64).map_err(|e| SqlError::Other(e.message))?;
        self.run(
            "UPDATE agents SET cwd = COALESCE(?, cwd), via = ?, last_seen = ?, pid = COALESCE(?, pid), ended_at = NULL WHERE id = ?",
            &[cwd, via, n(now), pid, id.as_str().into()],
        )?;
        Ok(())
    }
    pub fn ended(&self, agent: &str, now: f64) -> Result<()> {
        let Some((app, vendor)) = crate::agents::split_session(agent) else { return Ok(()) };
        self.run("UPDATE agents SET ended_at = ? WHERE machine = ? AND app = ? AND vendor_id = ? AND via IS NOT NULL", &[n(now), LOCAL.into(), app.into(), vendor.into()])?;
        Ok(())
    }
    /// An agent's contact: `{ agent, app, cwd, via, at, ended_at, pid, id }`,
    /// its session as `agent` and its `agt_` as `id`; none for an agent
    /// never in touch.
    pub fn contact(&self, agent: &str) -> Result<Option<Row>> {
        let Some((app, vendor)) = crate::agents::split_session(agent) else { return Ok(None) };
        self.get(&format!("{CONTACT} AND app = ? AND vendor_id = ?"), &[LOCAL.into(), app.into(), vendor.into()])
    }
    pub fn contacts(&self, since: f64) -> Result<Vec<Row>> {
        self.all(&format!("{CONTACT} AND last_seen >= ? ORDER BY rowid"), &[LOCAL.into(), n(since)])
    }

    // ---------- pins: the process (pid and start time) holding a session ----------

    pub fn pins(&self, agent: &str) -> Result<Vec<Row>> {
        self.all("SELECT pid, start, sure, at FROM pins WHERE agent = ?", &[agent.into()])
    }
    /// The sessions pinned to a process.
    pub fn pinned_to(&self, pid: f64) -> Result<Vec<Row>> {
        self.all("SELECT agent, start, sure, at FROM pins WHERE pid = ?", &[n(pid)])
    }
    pub fn pin(&self, agent: &str, pid: f64, start: f64, sure: bool, now: f64) -> Result<()> {
        self.run(
            "INSERT INTO pins (agent, pid, start, sure, at) VALUES (?, ?, ?, ?, ?) ON CONFLICT(agent, pid, start) DO UPDATE SET sure = MAX(pins.sure, excluded.sure), at = excluded.at",
            &[agent.into(), n(pid), n(start), n(if sure { 1.0 } else { 0.0 }), n(now)],
        )?;
        Ok(())
    }
    /// Takes back the guesses for an agent once its own process has spoken.
    pub fn drop_guesses(&self, agent: &str) -> Result<()> {
        self.run("DELETE FROM pins WHERE agent = ? AND sure = 0", &[agent.into()])?;
        Ok(())
    }
    pub fn unpin(&self, agent: &str, pid: f64, start: f64) -> Result<()> {
        self.run("DELETE FROM pins WHERE agent = ? AND pid = ? AND start = ?", &[agent.into(), n(pid), n(start)])?;
        Ok(())
    }

    // ---------- messages ----------

    /// A message, delivered to its recipients: its id. `m` is `{ sender,
    /// target, scope, body, replyTo, recipients, envelope }`; an envelope
    /// is kept as its JSON text. Stored for all of them or not at all.
    pub fn send(&self, m: &Value, now: f64) -> Result<f64> {
        let envelope = match m.get("envelope") {
            Some(e) if xenonet_text::text::truthy(Some(e)) => Bind::Text(xenonet_text::json::stringify(e, 0)),
            _ => Bind::Null,
        };
        self.transaction(|| {
            let c = self.run(
                "INSERT INTO messages (sender, target, scope, body, reply_to, created_at, envelope) VALUES (?, ?, ?, ?, ?, ?, ?)",
                &[field(m, "sender", 1)?, field(m, "target", 2)?, field_or_null(m, "scope", 3)?, field(m, "body", 4)?, field_or_null(m, "replyTo", 5)?, n(now), envelope],
            )?;
            let id = c.last_insert_rowid as f64;
            for r in recipients(m.get("recipients"))? {
                let agent = Bind::scalar(&r).ok_or_else(|| sql::unbindable(2))?;
                self.run("INSERT OR IGNORE INTO deliveries (message_id, agent) VALUES (?, ?)", &[n(id), agent])?;
            }
            Ok(id)
        })
    }
    pub fn deliver(&self, id: f64, agent: &str) -> Result<()> {
        self.run("INSERT OR IGNORE INTO deliveries (message_id, agent) VALUES (?, ?)", &[n(id), agent.into()])?;
        Ok(())
    }
    /// Messages to everyone in a repo since `since` that didn't go to
    /// `agent` and aren't its own: what it missed by joining later.
    pub fn missed(&self, scope: &str, agent: &str, since: f64) -> Result<Vec<Row>> {
        self.all(MISSED, &[scope.into(), n(since), agent.into(), agent.into()])
    }
    pub fn message(&self, id: f64) -> Result<Option<Row>> {
        self.get("SELECT * FROM messages WHERE id = ?", &[n(id)])
    }
    pub fn unseen(&self, agent: &str) -> Result<Vec<Row>> {
        self.all("SELECT m.* FROM deliveries d JOIN messages m ON m.id = d.message_id WHERE d.agent = ? AND d.seen_at IS NULL ORDER BY m.id", &[agent.into()])
    }
    /// The messages an agent takes, marked seen: the ids that were still
    /// unseen, which are this caller's alone. Two hooks, or a hook and a
    /// push, may ask for the same one at once.
    pub fn mark_seen(&self, agent: &str, ids: &[f64], now: f64) -> Result<Vec<f64>> {
        self.transaction(|| {
            let mut taken = Vec::new();
            for id in ids {
                let c = self.run("UPDATE deliveries SET seen_at = ? WHERE agent = ? AND message_id = ? AND seen_at IS NULL", &[n(now), agent.into(), n(*id)])?;
                if c.changes > 0 {
                    taken.push(*id);
                }
            }
            Ok(taken)
        })
    }
    /// Messages taken for a session that never got them wait for it again.
    pub fn mark_unseen(&self, agent: &str, ids: &[f64]) -> Result<()> {
        self.transaction(|| {
            for id in ids {
                self.run("UPDATE deliveries SET seen_at = NULL WHERE agent = ? AND message_id = ?", &[agent.into(), n(*id)])?;
            }
            Ok(())
        })
    }
    /// Who a message went to, and who has seen it.
    pub fn deliveries(&self, id: f64) -> Result<Vec<Row>> {
        self.all("SELECT agent, seen_at FROM deliveries WHERE message_id = ?", &[n(id)])
    }
    pub fn recent(&self, since: f64) -> Result<Vec<Row>> {
        self.all("SELECT * FROM messages WHERE created_at >= ? ORDER BY id", &[n(since)])
    }

    // ---------- claims ----------

    /// A claim: `{ project, path, agent, author, host, checkout, pattern,
    /// branch, note, created_at, expires_at }`, in place of the same
    /// agent's claim of that path in that project. `host` is null for this
    /// machine's own.
    pub fn claim(&self, r: &Value) -> Result<()> {
        let f = |k: &str, at| field_or_null(r, k, at);
        self.transaction(|| {
            self.run(
                "DELETE FROM claims WHERE project = ? AND path = ? AND agent = ? AND host IS ?",
                &[field(r, "project", 1)?, field(r, "path", 2)?, field(r, "agent", 3)?, f("host", 4)?],
            )?;
            self.run(
                "INSERT INTO claims (project, path, agent, author, host, checkout, pattern, branch, note, created_at, expires_at) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
                &[
                    field(r, "project", 1)?,
                    field(r, "path", 2)?,
                    field(r, "agent", 3)?,
                    field(r, "author", 4)?,
                    f("host", 5)?,
                    f("checkout", 6)?,
                    f("pattern", 7)?,
                    f("branch", 8)?,
                    f("note", 9)?,
                    field(r, "created_at", 10)?,
                    field(r, "expires_at", 11)?,
                ],
            )?;
            Ok(())
        })
    }
    /// This machine's claims let go: all of an agent's (`patterns` None), or
    /// those of `patterns`. The claims it let go, for the network.
    pub fn release(&self, agent: &str, patterns: Option<&[String]>) -> Result<Vec<Row>> {
        self.transaction(|| {
            let mut out = Vec::new();
            let rows = self.all("SELECT * FROM claims WHERE agent = ? AND host IS NULL ORDER BY id", &[agent.into()])?;
            for r in rows {
                if patterns.is_some_and(|ps| !ps.iter().any(|p| r.text("pattern") == Some(p.as_str()))) {
                    continue;
                }
                self.run("DELETE FROM claims WHERE id = ?", &[num(r.get("id"))])?;
                out.push(r);
            }
            Ok(out)
        })
    }
    /// Another host's claims let go: one path of one agent's in a project,
    /// or (`path` None) all that agent's there. How many went.
    pub fn release_remote(&self, host: &str, agent: &str, project: &str, path: Option<&str>) -> Result<f64> {
        let gone = match path {
            Some(p) => self.run("DELETE FROM claims WHERE host = ? AND agent = ? AND project = ? AND path = ?", &[host.into(), agent.into(), project.into(), p.into()])?,
            None => self.run("DELETE FROM claims WHERE host = ? AND agent = ? AND project = ?", &[host.into(), agent.into(), project.into()])?,
        };
        Ok(gone.changes as f64)
    }
    /// The claims that hold, this machine's and other hosts', earliest
    /// first, ties by their author's key id: the first is the one that
    /// stands (claims are advisory).
    pub fn claims(&self, now: f64) -> Result<Vec<Row>> {
        self.all("SELECT * FROM claims WHERE expires_at >= ? ORDER BY created_at, author", &[n(now)])
    }
    /// The claims that hold in one project, in the same order. Another
    /// machine's agent's hold only while it's at work there, as its
    /// presence has it (`set_net_presence`).
    pub fn claims_in(&self, project: &str, now: f64) -> Result<Vec<Row>> {
        self.all(
            "SELECT * FROM claims WHERE project = ? AND expires_at >= ? AND NOT EXISTS (SELECT 1 FROM agents WHERE agents.id = claims.agent AND agents.ended_at IS NOT NULL) ORDER BY created_at, author",
            &[project.into(), n(now)],
        )
    }
    /// How many claims another host has here.
    pub fn remote_claim_count(&self, host: &str) -> Result<f64> {
        Ok(self.get("SELECT COUNT(*) AS n FROM claims WHERE host = ?", &[host.into()])?.and_then(|r| r.num("n")).unwrap_or(0.0))
    }

    // ---------- the projects an actor's grant claims in ----------

    /// The projects a grant may claim in, in place of those before.
    pub fn set_grant_projects(&self, token: &str, projects: &[String]) -> Result<()> {
        self.transaction(|| {
            self.run("DELETE FROM grant_projects WHERE token = ?", &[token.into()])?;
            for p in projects {
                self.run("INSERT OR IGNORE INTO grant_projects (token, project) VALUES (?, ?)", &[token.into(), p.into()])?;
            }
            Ok(())
        })
    }
    /// The projects a grant may claim in; None when it names none.
    pub fn grant_projects(&self, token: &str) -> Result<Option<Vec<String>>> {
        let rows = self.all("SELECT project FROM grant_projects WHERE token = ? ORDER BY project", &[token.into()])?;
        let out: Vec<String> = rows.iter().filter_map(|r| r.text("project").map(str::to_string)).collect();
        Ok((!out.is_empty()).then_some(out))
    }

    // ---------- focus ----------

    /// Sets what an agent says it's doing; an empty text takes it away (and
    /// says what that changed).
    pub fn set_focus(&self, agent: &str, text: &str, now: f64) -> Result<Option<Changes>> {
        if text.is_empty() {
            return self.run("DELETE FROM focus WHERE agent = ?", &[agent.into()]).map(Some);
        }
        self.run(
            "INSERT INTO focus (agent, text, at) VALUES (?, ?, ?) ON CONFLICT(agent) DO UPDATE SET text = excluded.text, at = excluded.at",
            &[agent.into(), text.into(), n(now)],
        )?;
        Ok(None)
    }
    pub fn focus(&self, agent: &str) -> Result<Option<Row>> {
        self.get("SELECT text, at FROM focus WHERE agent = ?", &[agent.into()])
    }

    // ---------- actors ----------

    pub fn actor_rows(&self) -> Result<Vec<Row>> {
        self.all("SELECT * FROM actors ORDER BY created_at, rowid", &[])
    }
    pub fn actor_row(&self, slug: &str) -> Result<Option<Row>> {
        self.get("SELECT * FROM actors WHERE slug = ?", &[slug.into()])
    }
    /// A row as the actors keep it: everything but the token, which only
    /// registering, allowing and rotating touch. Columns left out take
    /// their defaults on a new row, and are cleared on one that's there.
    pub fn save_actor(&self, row: &Value) -> Result<()> {
        let values: serde_json::Map<String, Value> = actor_defaults().into_iter().map(|(k, d)| (k.to_string(), row.get(k).cloned().unwrap_or(d))).collect();
        self.run_record(
            "INSERT INTO actors (slug, kind, name, product, via, heartbeat_ms, identity, enabled, created_at, allowed_at, last_seen, presence, presence_at, status, status_at, seq)
         VALUES (:slug, :kind, :name, :product, :via, :heartbeat_ms, :identity, :enabled, :created_at, :allowed_at, :last_seen, :presence, :presence_at, :status, :status_at, :seq)
         ON CONFLICT(slug) DO UPDATE SET kind = excluded.kind, name = excluded.name, product = excluded.product, via = excluded.via,
           heartbeat_ms = excluded.heartbeat_ms, identity = excluded.identity, enabled = excluded.enabled, allowed_at = excluded.allowed_at, last_seen = excluded.last_seen,
           presence = excluded.presence, presence_at = excluded.presence_at, status = excluded.status, status_at = excluded.status_at, seq = excluded.seq",
            &values,
        )?;
        Ok(())
    }
    /// An actor gone: its row, events and targets.
    pub fn remove_actor(&self, slug: &str) -> Result<()> {
        let id = format!("actor:{slug}");
        self.transaction(|| {
            self.run("DELETE FROM actors WHERE slug = ?", &[slug.into()])?;
            self.run("DELETE FROM actor_events WHERE actor = ?", &[(&id).into()])?;
            self.run("DELETE FROM actor_targets WHERE actor = ?", &[(&id).into()])?;
            Ok(())
        })
    }
    /// An actor's record let go and the actor kept: its events and targets.
    pub fn forget_actor(&self, slug: &str) -> Result<()> {
        let id = format!("actor:{slug}");
        self.transaction(|| {
            self.run("DELETE FROM actor_events WHERE actor = ?", &[(&id).into()])?;
            self.run("DELETE FROM actor_targets WHERE actor = ?", &[(&id).into()])?;
            Ok(())
        })
    }
    /// An event: `{ id, actor, at, kind, target, detail, via, facts, ref }`.
    pub fn add_actor_event(&self, e: &Value) -> Result<()> {
        self.run(
            "INSERT INTO actor_events (id, actor, at, kind, target, detail, via, facts, ref) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)",
            &[
                field(e, "id", 1)?,
                field(e, "actor", 2)?,
                field(e, "at", 3)?,
                field(e, "kind", 4)?,
                field_or_null(e, "target", 5)?,
                field_or_null(e, "detail", 6)?,
                field(e, "via", 7)?,
                field_or_null(e, "facts", 8)?,
                field_or_null(e, "ref", 9)?,
            ],
        )?;
        Ok(())
    }
    /// An actor's last `limit` events, newest last.
    pub fn last_actor_events(&self, actor: &str, limit: f64) -> Result<Vec<Row>> {
        let mut rows = self.all("SELECT * FROM actor_events WHERE actor = ? ORDER BY at DESC, rowid DESC LIMIT ?", &[actor.into(), n(limit)])?;
        rows.reverse();
        Ok(rows)
    }
    /// Events since `since`, oldest first, at most `limit`: only `only`'s,
    /// or all but `except`'s.
    pub fn actor_events_since(&self, since: f64, limit: f64, only: Option<&str>, except: Option<&str>) -> Result<Vec<Row>> {
        match only.filter(|o| !o.is_empty()) {
            Some(only) => self.all("SELECT * FROM actor_events WHERE actor = ? AND at >= ? ORDER BY at, rowid LIMIT ?", &[only.into(), n(since), n(limit)]),
            None => self.all("SELECT * FROM actor_events WHERE at >= ? AND actor IS NOT ? ORDER BY at, rowid LIMIT ?", &[n(since), except.into(), n(limit)]),
        }
    }
    /// How many events of each kind each actor has had since `since`.
    pub fn actor_event_counts(&self, since: f64) -> Result<Vec<Row>> {
        self.all("SELECT actor, kind, count(*) AS n FROM actor_events WHERE at >= ? GROUP BY actor, kind", &[n(since)])
    }
    /// The targets of each actor's spawned events since `since`, the first
    /// time from each source.
    pub fn actor_spawns(&self, since: f64) -> Result<Vec<Row>> {
        self.all("SELECT actor, target, via, MIN(at) AS at FROM actor_events WHERE kind = 'spawned' AND target IS NOT NULL AND at >= ? GROUP BY actor, target, via", &[n(since)])
    }
    /// Whether an actor reported an event with this `ref` since `since`.
    pub fn has_actor_ref(&self, actor: &str, r: &str, since: f64) -> Result<bool> {
        Ok(self.get("SELECT 1 FROM actor_events WHERE actor = ? AND ref = ? AND at >= ? LIMIT 1", &[actor.into(), r.into(), n(since)])?.is_some())
    }
    pub fn actor_targets(&self) -> Result<Vec<Row>> {
        self.all("SELECT * FROM actor_targets", &[])
    }
    /// A target: `{ actor, target, relation, since, last_at }`.
    pub fn save_actor_target(&self, t: &Value) -> Result<()> {
        self.run(
            "INSERT INTO actor_targets (actor, target, relation, since, last_at) VALUES (?, ?, ?, ?, ?) ON CONFLICT(actor, target, relation) DO UPDATE SET since = MIN(actor_targets.since, excluded.since), last_at = MAX(actor_targets.last_at, excluded.last_at)",
            &[field(t, "actor", 1)?, field(t, "target", 2)?, field(t, "relation", 3)?, field(t, "since", 4)?, field(t, "last_at", 5)?],
        )?;
        Ok(())
    }
    pub fn drop_actor_target(&self, actor: &str, target: &str, relation: &str) -> Result<()> {
        self.run("DELETE FROM actor_targets WHERE actor = ? AND target = ? AND relation = ?", &[actor.into(), target.into(), relation.into()])?;
        Ok(())
    }
    /// What an actor's events of one kind said as facts since `since`,
    /// newest first, with the source that said it.
    pub fn actor_facts_since(&self, actor: &str, kind: &str, since: f64) -> Result<Vec<Row>> {
        self.all(
            "SELECT at, facts, via FROM actor_events WHERE actor = ? AND kind = ? AND at >= ? AND facts IS NOT NULL ORDER BY at DESC, rowid DESC LIMIT 200",
            &[actor.into(), kind.into(), n(since)],
        )
    }

    // ---------- actors' tokens, registrations, revoked tokens ----------
    //
    // A token is kept by its first Biscuit revocation id, in hex: never
    // the token. `rights` is the JSON list of the capability words it was
    // minted for.

    pub fn set_actor_token(&self, slug: &str, id: &str, rights: &str, at: f64) -> Result<()> {
        self.run("UPDATE actors SET token_id = ?, token_rights = ?, token_at = ? WHERE slug = ?", &[id.into(), rights.into(), n(at), slug.into()])?;
        Ok(())
    }
    pub fn drop_actor_token(&self, slug: &str) -> Result<()> {
        // What it was allowed stays, for the window and for a new token.
        self.run("UPDATE actors SET token_id = NULL, token_at = NULL WHERE slug = ?", &[slug.into()])?;
        Ok(())
    }
    pub fn touch_actor_token(&self, slug: &str, at: f64) -> Result<()> {
        self.run("UPDATE actors SET token_at = ? WHERE slug = ?", &[n(at), slug.into()])?;
        Ok(())
    }
    pub fn actor_by_token(&self, id: &str) -> Result<Option<Row>> {
        self.get("SELECT slug, token_id, token_rights, token_at FROM actors WHERE token_id = ?", &[id.into()])
    }
    /// Each actor's token as XenoNet's window may see it: whether it has
    /// one, and when it was last used (or made). Never its id.
    pub fn actor_token_times(&self) -> Result<Vec<Value>> {
        Ok(self
            .all("SELECT slug, token_id IS NOT NULL AS has_token, token_at, gateway_id IS NOT NULL AS has_gateway, gateway_at FROM actors", &[])?
            .iter()
            .map(|r| json!({ "slug": r.get("slug").to_json(), "hasToken": truthy(r.get("has_token")), "at": r.get("token_at").to_json(), "hasGateway": truthy(r.get("has_gateway")), "gatewayAt": r.get("gateway_at").to_json() }))
            .collect())
    }
    pub fn actor_token(&self, slug: &str) -> Result<Option<Row>> {
        self.get("SELECT token_id, token_rights, token_at FROM actors WHERE slug = ? AND token_id IS NOT NULL", &[slug.into()])
    }
    pub fn stale_actor_tokens(&self, before: f64) -> Result<Vec<Row>> {
        self.all("SELECT slug, token_id, token_at FROM actors WHERE token_id IS NOT NULL AND token_at < ?", &[n(before)])
    }
    /// Actors you allowed whose token is gone (unused for 30 days): their
    /// slugs and names, never an id. One that reports only through the
    /// gateway isn't listed while its gateway token stands.
    pub fn expired_actor_tokens(&self) -> Result<Vec<Value>> {
        Ok(self
            .all("SELECT slug, name FROM actors WHERE allowed_at IS NOT NULL AND token_id IS NULL AND gateway_id IS NULL ORDER BY allowed_at, rowid", &[])?
            .iter()
            .map(|r| json!({ "slug": r.get("slug").to_json(), "name": r.get("name").to_json() }))
            .collect())
    }
    /// The ids of the tokens that work now: each actor's own, its gateway
    /// token, and those of the registrations still waiting. The doctor
    /// holds the tokens it finds in repos to these, so a made-up one in a
    /// test fixture isn't taken for a leak. Never shown.
    pub fn issued_token_ids(&self) -> Result<Vec<String>> {
        Ok(self
            .all(
                "SELECT token_id AS id FROM actors WHERE token_id IS NOT NULL
                 UNION SELECT gateway_id FROM actors WHERE gateway_id IS NOT NULL
                 UNION SELECT token_id FROM actor_requests WHERE decision IS NULL",
                &[],
            )?
            .iter()
            .filter_map(|r| r.text("id").map(str::to_string))
            .collect())
    }
    /// A registration waiting for you: `{ id, slug, ask, token_id, asker,
    /// created_at, expires_at }`.
    pub fn add_actor_request(&self, r: &Value) -> Result<()> {
        self.run(
            "INSERT INTO actor_requests (id, slug, ask, token_id, asker, created_at, expires_at) VALUES (?, ?, ?, ?, ?, ?, ?)",
            &[
                field(r, "id", 1)?,
                field(r, "slug", 2)?,
                field(r, "ask", 3)?,
                field(r, "token_id", 4)?,
                field_or_null(r, "asker", 5)?,
                field(r, "created_at", 6)?,
                field(r, "expires_at", 7)?,
            ],
        )?;
        Ok(())
    }
    pub fn actor_request(&self, id: &str) -> Result<Option<Row>> {
        self.get("SELECT * FROM actor_requests WHERE id = ?", &[id.into()])
    }
    pub fn actor_request_by_token(&self, id: &str) -> Result<Option<Row>> {
        self.get("SELECT * FROM actor_requests WHERE token_id = ?", &[id.into()])
    }
    pub fn waiting_actor_requests(&self, now: f64) -> Result<Vec<Row>> {
        self.all("SELECT * FROM actor_requests WHERE decision IS NULL AND expires_at > ? ORDER BY created_at, rowid", &[n(now)])
    }
    pub fn lapsed_actor_requests(&self, now: f64) -> Result<Vec<Row>> {
        self.all("SELECT * FROM actor_requests WHERE decision IS NULL AND expires_at <= ?", &[n(now)])
    }
    /// Answers a waiting registration; whether it was still waiting.
    pub fn decide_actor_request(&self, id: &str, decision: &str, at: f64) -> Result<bool> {
        Ok(self.run("UPDATE actor_requests SET decision = ?, decided_at = ? WHERE id = ? AND decision IS NULL", &[decision.into(), n(at), id.into()])?.changes > 0)
    }
    /// When each registration since `since` was made, oldest first.
    pub fn actor_request_times(&self, since: f64) -> Result<Vec<Value>> {
        Ok(self.all("SELECT created_at FROM actor_requests WHERE created_at >= ? ORDER BY created_at", &[n(since)])?.iter().map(|r| r.get("created_at").to_json()).collect())
    }
    pub fn set_gateway_token(&self, slug: &str, id: &str, at: f64) -> Result<()> {
        self.run("UPDATE actors SET gateway_id = ?, gateway_at = ? WHERE slug = ?", &[id.into(), n(at), slug.into()])?;
        Ok(())
    }
    pub fn drop_gateway_token(&self, slug: &str) -> Result<()> {
        self.run("UPDATE actors SET gateway_id = NULL, gateway_at = NULL WHERE slug = ?", &[slug.into()])?;
        Ok(())
    }
    pub fn touch_gateway_token(&self, slug: &str, at: f64) -> Result<()> {
        self.run("UPDATE actors SET gateway_at = ? WHERE slug = ?", &[n(at), slug.into()])?;
        Ok(())
    }
    pub fn actor_by_gateway_token(&self, id: &str) -> Result<Option<Row>> {
        self.get("SELECT slug, gateway_id, gateway_at FROM actors WHERE gateway_id = ?", &[id.into()])
    }
    pub fn gateway_token(&self, slug: &str) -> Result<Option<Row>> {
        self.get("SELECT gateway_id, gateway_at FROM actors WHERE slug = ? AND gateway_id IS NOT NULL", &[slug.into()])
    }
    pub fn stale_gateway_tokens(&self, before: f64) -> Result<Vec<Row>> {
        self.all("SELECT slug, gateway_id, gateway_at FROM actors WHERE gateway_id IS NOT NULL AND gateway_at < ?", &[n(before)])
    }
    /// A token that stopped working, and why: `{ id, actor, reason, at }`,
    /// `id` its revocation id in hex, `actor` whom it was for (an actor's
    /// id, or an assistant's grant). The first reason stands.
    pub fn revoke_token(&self, r: &Value) -> Result<()> {
        self.run(
            "INSERT OR IGNORE INTO revoked (id, actor, reason, at) VALUES (?, ?, ?, ?)",
            &[field(r, "id", 1)?, field(r, "actor", 2)?, field(r, "reason", 3)?, field(r, "at", 4)?],
        )?;
        if let Some(id) = r.get("id").and_then(Value::as_str) {
            let hooks = self.on_revoke.read().map(|h| h.clone()).unwrap_or_default();
            for h in hooks {
                h(id);
            }
        }
        Ok(())
    }

    /// `f` hears of every token revoked from now on, by its id.
    pub fn on_revoke(&self, f: OnRevoke) {
        if let Ok(mut h) = self.on_revoke.write() {
            h.push(f);
        }
    }
    /// A revoked token, by any of its revocation ids in hex.
    pub fn revoked(&self, id: &str) -> Result<Option<Row>> {
        self.get("SELECT * FROM revoked WHERE id = ?", &[id.into()])
    }

    // ---------- grants' scopes ----------
    //
    // What a grant may use, beside its token: `sessions` (the selector of
    // sessions it may see and reach), `projects` (the JSON list of project
    // ids it may read), `identities` (the JSON list of accounts it may act
    // as; none set is today's default, the machine's own), `allows` (what
    // it may Allow of the prompts it answers: `{ sessions: "all" | [ids],
    // kinds: [prompt kinds], until }`; none, and its right to answer is a
    // Deny's), and `intents`, kept for when intents are built. Keyed by the
    // token's revocation id, so the scope goes with the token.

    /// A grant's scopes, made or changed: `{ token, actor, sessions?,
    /// projects?, identities?, allows?, at, until? }`; a field left out
    /// stays.
    pub fn put_scope(&self, r: &Value) -> Result<()> {
        let token = field(r, "token", 1)?;
        self.transaction(|| {
            self.run("INSERT OR IGNORE INTO grant_scopes (token, actor, at) VALUES (?, ?, ?)", &[token.clone(), field(r, "actor", 2)?, field(r, "at", 3)?])?;
            self.run("UPDATE grant_scopes SET at = ? WHERE token = ?", &[field(r, "at", 1)?, token.clone()])?;
            // Each column the caller names; the names are this list's.
            for k in ["sessions", "projects", "identities", "allows", "until"] {
                if r.get(k).is_some() {
                    self.run(&format!("UPDATE grant_scopes SET {k} = ? WHERE token = ?"), &[field_or_null(r, k, 1)?, token.clone()])?;
                }
            }
            Ok(())
        })
    }
    /// A grant's scopes, by its token's revocation id.
    pub fn scope(&self, token: &str) -> Result<Option<Row>> {
        self.get("SELECT * FROM grant_scopes WHERE token = ?", &[token.into()])
    }
    pub fn drop_scope(&self, token: &str) -> Result<()> {
        self.run("DELETE FROM grant_scopes WHERE token = ?", &[token.into()])?;
        Ok(())
    }

    // ---------- remote connections ----------

    pub fn meta(&self, key: &str) -> Result<Value> {
        Ok(self.get("SELECT value FROM assistant_meta WHERE key = ?", &[key.into()])?.map_or(Value::Null, |r| match r.get("value") {
            Cell::Null => Value::Null,
            c => c.to_json(),
        }))
    }
    pub fn set_meta(&self, key: &str, value: &str) -> Result<()> {
        self.run("INSERT INTO assistant_meta (key, value) VALUES (?, ?) ON CONFLICT(key) DO UPDATE SET value = excluded.value", &[key.into(), value.into()])?;
        Ok(())
    }
    /// A connection: a record with its columns' names.
    pub fn add_connection(&self, row: &Value) -> Result<()> {
        self.run_record(
            "INSERT INTO actor_connections (connection_id, actor_slug, adapter_id, provider, transport_kind, transport_binding, label, device_alias, audience_description, audience_verification, audience_scope, state, created_at)
         VALUES (:connection_id, :actor_slug, :adapter_id, :provider, :transport_kind, :transport_binding, :label, :device_alias, :audience_description, :audience_verification, :audience_scope, 'active', :created_at)",
            &record(row),
        )?;
        Ok(())
    }
    pub fn connection(&self, id: &str) -> Result<Option<Row>> {
        self.get("SELECT * FROM actor_connections WHERE connection_id = ?", &[id.into()])
    }
    pub fn connections_of(&self, slug: &str) -> Result<Vec<Row>> {
        self.all("SELECT * FROM actor_connections WHERE actor_slug = ? ORDER BY created_at, rowid", &[slug.into()])
    }
    pub fn connections(&self) -> Result<Vec<Row>> {
        self.all("SELECT * FROM actor_connections ORDER BY created_at, rowid", &[])
    }
    /// How a connection's transport is set up, as JSON text; never a secret.
    pub fn set_transport_binding(&self, id: &str, binding: Option<&str>) -> Result<()> {
        self.run("UPDATE actor_connections SET transport_binding = ? WHERE connection_id = ?", &[binding.into(), id.into()])?;
        Ok(())
    }
    pub fn end_connection(&self, id: &str, at: f64) -> Result<()> {
        self.run("UPDATE actor_connections SET state = 'revoked', revoked_at = COALESCE(revoked_at, ?) WHERE connection_id = ?", &[n(at), id.into()])?;
        Ok(())
    }
    /// A grant: a record with its columns' names.
    pub fn add_grant(&self, row: &Value) -> Result<()> {
        self.run_record(
            "INSERT INTO actor_grants (grant_id, connection_id, device_id, permissions, field_policy, data_mode, lookback_ms, revision, token_id, created_at, expires_at)
         VALUES (:grant_id, :connection_id, :device_id, :permissions, :field_policy, :data_mode, :lookback_ms, 1, :token_id, :created_at, :expires_at)",
            &record(row),
        )?;
        Ok(())
    }
    pub fn grant(&self, id: &str) -> Result<Option<Row>> {
        self.get("SELECT * FROM actor_grants WHERE grant_id = ?", &[id.into()])
    }
    pub fn grants(&self) -> Result<Vec<Row>> {
        self.all("SELECT * FROM actor_grants ORDER BY created_at, rowid", &[])
    }
    /// A grant's scope changed (the fields of `c` it has of
    /// field_policy, data_mode, token_id and expires_at): its revision moves on. Whether it was changed (it isn't
    /// once revoked).
    pub fn change_grant(&self, id: &str, c: &Value) -> Result<bool> {
        let sets: Vec<(&str, &Value)> = ["field_policy", "data_mode", "token_id", "expires_at"].into_iter().filter_map(|k| Some((k, c.get(k)?))).collect();
        let mut parts: Vec<String> = sets.iter().map(|(k, _)| format!("{k} = ?")).collect();
        parts.push("revision = revision + 1".into());
        let q = format!("UPDATE actor_grants SET {} WHERE grant_id = ? AND revoked_at IS NULL", parts.join(", "));
        let mut args = Vec::with_capacity(sets.len() + 1);
        for (i, (_, v)) in sets.iter().enumerate() {
            args.push(Bind::scalar(v).ok_or_else(|| sql::unbindable(i + 1))?);
        }
        args.push(id.into());
        Ok(self.run(&q, &args)?.changes > 0)
    }
    /// Revoked, for good: the first reason stands, and the revision moves on.
    pub fn revoke_grant(&self, id: &str, reason: &str, at: f64) -> Result<bool> {
        Ok(self
            .run(
                "UPDATE actor_grants SET revoked_at = ?, revoked_reason = ?, revision = revision + 1 WHERE grant_id = ? AND revoked_at IS NULL",
                &[n(at), reason.into(), id.into()],
            )?
            .changes
            > 0)
    }
    pub fn touch_grant(&self, id: &str, at: f64) -> Result<()> {
        self.run("UPDATE actor_grants SET last_used_at = ? WHERE grant_id = ?", &[n(at), id.into()])?;
        self.run("UPDATE actor_connections SET last_used_at = ? WHERE connection_id = (SELECT connection_id FROM actor_grants WHERE grant_id = ?)", &[n(at), id.into()])?;
        Ok(())
    }
    /// An account link: a record with its columns' names.
    pub fn add_account_link(&self, row: &Value) -> Result<()> {
        self.run_record(
            "INSERT INTO actor_account_links (link_id, actor_slug, identity_id, issuer, provider, workspace, proof_status, proof_method, subject_binding, checked_at, expires_at, created_at)
         VALUES (:link_id, :actor_slug, :identity_id, :issuer, :provider, :workspace, :proof_status, :proof_method, :subject_binding, :checked_at, :expires_at, :created_at)",
            &record(row),
        )?;
        Ok(())
    }
    pub fn account_links(&self, slug: &str) -> Result<Vec<Row>> {
        self.all("SELECT * FROM actor_account_links WHERE actor_slug = ? ORDER BY created_at, rowid", &[slug.into()])
    }
    pub fn drop_account_link(&self, id: &str) -> Result<()> {
        self.run("DELETE FROM actor_account_links WHERE link_id = ?", &[id.into()])?;
        Ok(())
    }
    /// A verified account link's lapse, when the account changed.
    pub fn expire_account_link(&self, id: &str, at: f64) -> Result<()> {
        self.run("UPDATE actor_account_links SET expires_at = ? WHERE link_id = ?", &[n(at), id.into()])?;
        Ok(())
    }
    /// An external ref: a record with its columns' names.
    pub fn add_external_ref(&self, row: &Value) -> Result<()> {
        self.run_record(
            "INSERT INTO actor_external_refs (external_ref_id, actor_slug, adapter_id, issuer, account_binding, external_actor_id, verified_at)
         VALUES (:external_ref_id, :actor_slug, :adapter_id, :issuer, :account_binding, :external_actor_id, :verified_at)",
            &record(row),
        )?;
        Ok(())
    }
    /// The ref with `k`'s adapter_id, issuer, account_binding and
    /// external_actor_id.
    pub fn external_ref(&self, k: &Value) -> Result<Option<Row>> {
        self.get(
            "SELECT * FROM actor_external_refs WHERE adapter_id = ? AND issuer = ? AND account_binding = ? AND external_actor_id = ?",
            &[field(k, "adapter_id", 1)?, field(k, "issuer", 2)?, field(k, "account_binding", 3)?, field(k, "external_actor_id", 4)?],
        )
    }
    pub fn external_refs(&self, slug: &str) -> Result<Vec<Row>> {
        self.all("SELECT * FROM actor_external_refs WHERE actor_slug = ?", &[slug.into()])
    }
    /// A remote read logged: `{ at, kind, request_id, grant_id,
    /// grant_revision, actor, connection_id, operation, result, latency_ms,
    /// bytes, projects }`, the ids and counts it hasn't left NULL.
    pub fn add_audit(&self, a: &Value) -> Result<()> {
        self.run(
            "INSERT INTO assistant_audit (at, kind, request_id, grant_id, grant_revision, actor, connection_id, operation, result, latency_ms, bytes, projects) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
            &[
                field(a, "at", 1)?,
                field(a, "kind", 2)?,
                field_or_null(a, "request_id", 3)?,
                field_or_null(a, "grant_id", 4)?,
                field_or_null(a, "grant_revision", 5)?,
                field_or_null(a, "actor", 6)?,
                field_or_null(a, "connection_id", 7)?,
                field(a, "operation", 8)?,
                field(a, "result", 9)?,
                field_or_null(a, "latency_ms", 10)?,
                field_or_null(a, "bytes", 11)?,
                field_or_null(a, "projects", 12)?,
            ],
        )?;
        Ok(())
    }
    /// The newest `limit` records since `since`, newest first: only
    /// `grant`'s when it's given.
    pub fn audit(&self, since: f64, limit: f64, grant: Option<&str>) -> Result<Vec<Row>> {
        match grant.filter(|g| !g.is_empty()) {
            Some(grant) => self.all("SELECT * FROM assistant_audit WHERE at >= ? AND grant_id = ? ORDER BY id DESC LIMIT ?", &[n(since), grant.into(), n(limit)]),
            None => self.all("SELECT * FROM assistant_audit WHERE at >= ? ORDER BY id DESC LIMIT ?", &[n(since), n(limit)]),
        }
    }
}

fn truthy(c: &Cell) -> bool {
    match c {
        Cell::Null => false,
        Cell::Int(i) => *i != 0,
        Cell::Real(f) => *f != 0.0 && !f.is_nan(),
        Cell::Text(s) => !s.is_empty(),
        Cell::Blob(_) => true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_store_keeps_messages() {
        let s = EngineStore::memory(1000.0).unwrap();
        let id = s.send(&json!({ "sender": "claude:a", "target": "codex:b", "body": "hi", "recipients": ["codex:b"] }), 1000.0).unwrap();
        assert_eq!(id, 1.0);
        let unseen = s.unseen("codex:b").unwrap();
        assert_eq!(unseen.len(), 1);
        assert_eq!(unseen[0].get("created_at"), &Cell::Int(1000));
        assert_eq!(row_json(&unseen[0])["created_at"], Value::from(1000), "read as a number");
        s.touch("claude:a", &json!({ "app": "claude", "via": "mcp" }), 5.0).unwrap();
        assert_eq!(s.contact("claude:a").unwrap().unwrap().get("pid"), &Cell::Null);
        assert!(matches!(s.touch("claude:a", &json!({ "via": "mcp" }), 5.0), Err(SqlError::Bind(_))));
    }

    #[test]
    fn what_a_later_agent_missed_is_found_by_its_index() {
        let s = EngineStore::memory(1000.0).unwrap();
        let said =
            |sender: &str, scope: &str, to: &str, at: f64| s.send(&json!({ "sender": sender, "target": "repo:x", "scope": scope, "body": "hi", "recipients": [to] }), at).unwrap();
        said("claude:a", "/w/x/.git", "claude:c", 10.0);
        let missed = said("claude:a", "/w/x/.git", "claude:c", 1000.0);
        said("claude:a", "/w/x/.git", "codex:b", 1000.0);
        said("codex:b", "/w/x/.git", "claude:a", 1000.0);
        said("claude:a", "/w/y/.git", "claude:c", 1000.0);
        let ids: Vec<Option<f64>> = s.missed("/w/x/.git", "codex:b", 500.0).unwrap().iter().map(|m| m.num("id")).collect();
        assert_eq!(ids, [Some(missed)], "not one from before, one it has, its own, or another repo's");
        let plan = s.all(&format!("EXPLAIN QUERY PLAN {MISSED}"), &["/w/x/.git".into(), n(0.0), "codex:b".into(), "codex:b".into()]).unwrap();
        let plan: Vec<&str> = plan.iter().filter_map(|r| r.text("detail")).collect();
        assert!(plan.iter().any(|d| d.contains("messages_by_scope")) && !plan.iter().any(|d| d.starts_with("SCAN")), "{plan:?}");
    }

    #[test]
    fn a_message_is_taken_once_however_many_ask() {
        let s = EngineStore::memory(1000.0).unwrap();
        let ids: Vec<f64> =
            (0..200).map(|i| s.send(&json!({ "sender": "claude:a", "target": "codex:b", "body": format!("{i}"), "recipients": ["codex:b"] }), 1000.0).unwrap()).collect();
        let start = std::sync::Barrier::new(2);
        let taker = || {
            start.wait();
            ids.iter().flat_map(|id| s.mark_seen("codex:b", &[*id], 1001.0).unwrap()).collect::<Vec<f64>>()
        };
        let mut got = std::thread::scope(|t| {
            let (a, b) = (t.spawn(taker), t.spawn(taker));
            [a.join().unwrap(), b.join().unwrap()].concat()
        });
        got.sort_by(f64::total_cmp);
        assert_eq!(got, ids, "each once");
        s.mark_unseen("codex:b", &ids[..1]).unwrap();
        assert_eq!(s.mark_seen("codex:b", &ids, 1002.0).unwrap(), ids[..1], "only what was put back");
    }

    #[test]
    fn the_network_keeps_presence_receipts_claims_and_handoffs() {
        let s = EngineStore::memory(1000.0).unwrap();
        s.set_net_presence("laptop", 5.0, 1000.0, true, "", "[]").unwrap();
        s.set_net_presence("laptop", 6.0, 1001.0, false, "", "[{\"id\":\"claude:x\"}]").unwrap();
        assert_eq!(s.net_presence("laptop").unwrap().unwrap().num("counter"), Some(6.0));
        let id = s
            .send(&json!({ "sender": "claude:a", "target": "agt_laptopsxaaaaaaaaaaaaaaaaaaaaaaaa", "body": "hi", "recipients": ["agt_laptopsxaaaaaaaaaaaaaaaaaaaaaaaa"] }), 1000.0)
            .unwrap();
        s.set_message_net(id, None, "msg_1").unwrap();
        s.set_delivery_net(id, "agt_laptopsxaaaaaaaaaaaaaaaaaaaaaaaa", "laptop", "{}").unwrap();
        assert_eq!(s.outbox(0.0).unwrap().len(), 1, "it waits for its receipt");
        assert!(s.set_receipt(id, "agt_laptopsxaaaaaaaaaaaaaaaaaaaaaaaa", "seen", 1002.0).unwrap());
        assert!(!s.set_receipt(id, "agt_laptopsxaaaaaaaaaaaaaaaaaaaaaaaa", "stored", 1003.0).unwrap(), "never back to an earlier state");
        assert_eq!(s.outbox(0.0).unwrap().len(), 0);
        // Stored there and not read in the outbox's week: unread here, until
        // it's read after all.
        let later = s
            .send(&json!({ "sender": "claude:a", "target": "agt_laptopsyaaaaaaaaaaaaaaaaaaaaaaaa", "body": "hi", "recipients": ["agt_laptopsyaaaaaaaaaaaaaaaaaaaaaaaa"] }), 1000.0)
            .unwrap();
        s.set_delivery_net(later, "agt_laptopsyaaaaaaaaaaaaaaaaaaaaaaaa", "laptop", "{}").unwrap();
        assert!(s.set_receipt(later, "agt_laptopsyaaaaaaaaaaaaaaaaaaaaaaaa", "stored", 1001.0).unwrap());
        assert_eq!(s.unread_since(1000.0, 5000.0).unwrap().len(), 0, "not a week yet");
        let gone = s.unread_since(1001.0, 5000.0).unwrap();
        assert_eq!(gone.iter().map(|r| r.text("agent").unwrap().to_string()).collect::<Vec<_>>(), ["agt_laptopsyaaaaaaaaaaaaaaaaaaaaaaaa"], "the seen one stays seen");
        assert_eq!(s.delivery(later, "agt_laptopsyaaaaaaaaaaaaaaaaaaaaaaaa").unwrap().unwrap().text("receipt"), Some("unread"));
        assert_eq!(s.unread_since(1001.0, 5001.0).unwrap().len(), 0, "once");
        assert!(s.set_receipt(later, "agt_laptopsyaaaaaaaaaaaaaaaaaaaaaaaa", "seen", 5002.0).unwrap(), "read after all");
        assert_eq!(s.message_by_mid("msg_1", None).unwrap().unwrap().num("id"), Some(id));
        assert!(s.message_by_mid("msg_1", Some("laptop")).unwrap().is_none());
        let theirs = json!({ "project": "prj_a", "path": "src/a.rs", "agent": "agt_laptopsxaaaaaaaaaaaaaaaaaaaaaaaa", "author": "xns1_laptop", "host": "laptop", "branch": "main", "created_at": 900.0, "expires_at": 2000.0 });
        s.claim(&theirs).unwrap();
        let mine = json!({ "project": "prj_a", "path": "src/", "agent": "claude:a", "author": "xns1_here", "pattern": "/w/a/src/", "created_at": 950.0, "expires_at": 2000.0 });
        s.claim(&mine).unwrap();
        let held: Vec<String> = s.claims_in("prj_a", 1000.0).unwrap().iter().map(|r| r.text("agent").unwrap().to_string()).collect();
        assert_eq!(held, ["agt_laptopsxaaaaaaaaaaaaaaaaaaaaaaaa", "claude:a"], "the earliest first");
        assert_eq!(s.remote_claim_count("laptop").unwrap(), 1.0);
        // Its claim holds while its machine lists it at work; before it was
        // ever listed, too.
        let x = "agt_laptopsxaaaaaaaaaaaaaaaaaaaaaaaa";
        s.db().remote_agent(&xenonet_model::ids::AgentId::parse(x).unwrap(), "xns1_laptop", None, 1000).unwrap();
        for (counter, agents, holds) in [
            (7.0, "[]".to_string(), true),
            (8.0, json!([{ "id": x, "state": "idle" }]).to_string(), true),
            (9.0, "[]".to_string(), false),
            (10.0, json!([{ "id": x, "state": "working" }]).to_string(), true),
            (11.0, json!([{ "id": x, "state": "ended" }]).to_string(), false),
            (12.0, json!([{ "id": x }]).to_string(), true),
        ] {
            s.set_net_presence("laptop", counter, 1000.0, false, "", &agents).unwrap();
            assert_eq!(s.claims_in("prj_a", 1000.0).unwrap().len(), if holds { 2 } else { 1 }, "after {agents}");
        }
        // Out of reach, its machine lists nothing, and its claim stays until
        // the machine is back without it.
        for (back, holds) in [(json!([{ "id": x }]).to_string(), true), ("[]".to_string(), false)] {
            s.end_net_presence("laptop", 1000.0).unwrap();
            s.end_net_presence("laptop", 1000.0).unwrap();
            let row = s.net_presence("laptop").unwrap().unwrap();
            assert_eq!((row.num("counter"), row.text("agents")), (Some(0.0), Some("[]")));
            assert_eq!(s.net_presences().unwrap()[0].text("agents"), Some("[]"));
            assert_eq!(s.claims_in("prj_a", 1000.0).unwrap().len(), 2, "away, before {back}");
            s.set_net_presence("laptop", 12.0, 1000.0, false, "", &back).unwrap();
            assert_eq!(s.claims_in("prj_a", 1000.0).unwrap().len(), if holds { 2 } else { 1 }, "back with {back}");
        }
        assert_eq!(s.release("claude:a", Some(&["/w/a/other".into()])).unwrap().len(), 0, "a pattern it doesn't hold");
        assert_eq!(s.release("claude:a", None).unwrap()[0].text("path"), Some("src/"), "what went, for the network");
        s.claim(&mine).unwrap();
        assert_eq!(s.release_remote("laptop", "agt_laptopsxaaaaaaaaaaaaaaaaaaaaaaaa", "prj_a", Some("src/b.rs")).unwrap(), 0.0);
        s.set_grant_projects("t1", &["prj_a".into(), "prj_b".into()]).unwrap();
        assert_eq!(s.grant_projects("t1").unwrap(), Some(vec!["prj_a".to_string(), "prj_b".to_string()]));
        s.set_grant_projects("t1", &[]).unwrap();
        assert_eq!(s.grant_projects("t1").unwrap(), None, "a grant that names none");
        let h = json!({ "id": "hof_1", "host": "laptop", "maker": "claude:x", "created_at": 1000.0, "expires_at": 2000.0 });
        assert!(s.add_handoff(&h).unwrap());
        assert!(!s.add_handoff(&h).unwrap(), "once");
        assert!(s.take_handoff("hof_1", "claude:a", 1500.0).unwrap());
        assert!(!s.take_handoff("hof_1", "claude:b", 1501.0).unwrap(), "the first take wins");
        s.drop_net_host("laptop").unwrap();
        assert!(s.net_presence("laptop").unwrap().is_none());
        assert_eq!(s.claims_in("prj_a", 1000.0).unwrap().len(), 1, "a removed host's claims go with it, this machine's stay");
    }

    #[test]
    fn the_issued_tokens_are_the_ones_that_work_now() {
        let s = EngineStore::memory(1000.0).unwrap();
        assert_eq!(s.issued_token_ids().unwrap(), Vec::<String>::new());
        for (slug, token, gateway) in [("muse", Some("i-muse"), Some("g-muse")), ("wren", Some("i-wren"), None), ("moth", None, None)] {
            s.run(
                "INSERT INTO actors (slug, kind, name, via, created_at, token_id, gateway_id) VALUES (?, 'agent', ?, '[]', 1, ?, ?)",
                &[slug.into(), slug.into(), token.into(), gateway.into()],
            )
            .unwrap();
        }
        for (id, token, decision) in [("r1", "i-waiting", None), ("r2", "i-denied", Some("deny")), ("r3", "i-wren", Some("allow"))] {
            s.run(
                "INSERT INTO actor_requests (id, slug, ask, token_id, created_at, expires_at, decision) VALUES (?, 'heron', '{}', ?, 1, 2, ?)",
                &[id.into(), token.into(), decision.into()],
            )
            .unwrap();
        }
        // What a grant keeps open hears of its revocation as it's written.
        let heard = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
        let h = heard.clone();
        s.on_revoke(Arc::new(move |id: &str| h.lock().unwrap().push(id.to_string())));
        s.revoke_token(&json!({ "id": "i-old", "actor": "actor:muse", "reason": "rotated", "at": 5.0 })).unwrap();
        assert_eq!(*heard.lock().unwrap(), ["i-old"]);
        assert_eq!(s.revoked("i-old").unwrap().and_then(|r| r.text("reason").map(str::to_string)).as_deref(), Some("rotated"));
        let mut ids = s.issued_token_ids().unwrap();
        ids.sort();
        assert_eq!(ids, ["g-muse", "i-muse", "i-waiting", "i-wren"], "a revoked token, or a refused registration's, no longer works");
    }

    #[test]
    fn a_grants_scopes_go_by_its_token() {
        let s = EngineStore::memory(1000.0).unwrap();
        s.put_scope(&json!({ "token": "i1", "actor": "actor:muse", "sessions": "project:atlas", "at": 1.0, "until": 9.0 })).unwrap();
        s.put_scope(&json!({ "token": "i1", "actor": "actor:muse", "projects": "[\"prj_1\"]", "at": 2.0 })).unwrap();
        let allows = r#"{"sessions":"all","kinds":["read"],"until":5}"#;
        s.put_scope(&json!({ "token": "i1", "actor": "actor:muse", "allows": allows, "at": 3.0 })).unwrap();
        let r = s.scope("i1").unwrap().unwrap();
        assert_eq!(
            (r.text("sessions"), r.text("projects"), r.num("until"), r.text("identities"), r.text("allows")),
            (Some("project:atlas"), Some("[\"prj_1\"]"), Some(9.0), None, Some(allows)),
            "a field left out stays"
        );
        s.put_scope(&json!({ "token": "i1", "actor": "actor:muse", "allows": null, "at": 4.0 })).unwrap();
        assert_eq!(s.scope("i1").unwrap().unwrap().text("allows"), None, "ended");
        s.drop_scope("i1").unwrap();
        assert!(s.scope("i1").unwrap().is_none());
    }
}

/// The engine's tables, shared by the parts that use them (the engine,
/// the actors, the checks). The store takes each call in turn, so a call
/// may come back to it from within another's transaction on its thread.
#[derive(Clone)]
pub struct Shared(pub Arc<EngineStore>);

impl Shared {
    pub fn new(store: EngineStore) -> Self {
        Shared(Arc::new(store))
    }

    pub fn with<T>(&self, f: impl FnOnce(&EngineStore) -> T) -> T {
        f(&self.0)
    }

    /// `f` in a transaction of its own, unless this thread has one open
    /// already, without holding the store while `f` runs.
    pub fn transaction<T, E: From<SqlError>>(&self, f: impl FnOnce() -> std::result::Result<T, E>) -> std::result::Result<T, E> {
        self.0.transaction(f)
    }
}
