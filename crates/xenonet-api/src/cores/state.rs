//! XenoNetState (core/state.js), as server/index.js and its routes use it:
//! the map, the live state, search, stats, transcripts, the projects
//! folder and identities. Its events (pulse, activity, refusal, tokens,
//! graph, live) go to the service's Events, which the real core is given.

use super::{pending, Pending, R};
use async_trait::async_trait;
use serde_json::Value;

const M: &str = "core/state.js";

#[async_trait]
pub trait State: Send + Sync {
    /// `state.sources`: each source's name, ok and count.
    fn sources(&self) -> R<Value> {
        pending(M)
    }
    /// `state.blocks.health()`, each without its budget.
    fn blocks(&self) -> R<Value> {
        pending(M)
    }
    /// `state.graph`, null before the first refresh.
    fn graph(&self) -> R<Option<Value>> {
        pending(M)
    }
    async fn refresh(&self) -> R<Value> {
        pending(M)
    }
    fn live_snapshot(&self) -> R<Value> {
        pending(M)
    }
    /// `state.live.historySince(since)`.
    fn history_since(&self, _since: f64) -> R<Value> {
        pending(M)
    }
    async fn search_transcripts(&self, _q: &str) -> R<Value> {
        pending(M)
    }
    /// `state.search.status`.
    fn search_status(&self) -> R<Value> {
        pending(M)
    }
    /// `state.index.get(id)`.
    fn node(&self, _id: &str) -> R<Option<Value>> {
        pending(M)
    }
    /// `[...state.index.values()]`, in the index's order.
    fn nodes(&self) -> R<Vec<Value>> {
        pending(M)
    }
    /// `state.homeOf(id)`: the project or zone a session counts under.
    fn home_of(&self, _id: &str) -> R<Value> {
        pending(M)
    }
    fn title_of(&self, _id: Option<&str>) -> R<Value> {
        pending(M)
    }
    /// `state.live.collisionDiffs(a, b)`.
    fn collision_diffs(&self, _a: Option<&str>, _b: Option<&str>) -> R<Value> {
        pending(M)
    }
    async fn handoff(&self, _node: Option<&str>, _target: &str) -> R<Value> {
        pending(M)
    }
    fn digest(&self, _since: f64) -> R<Value> {
        pending(M)
    }
    fn day_log(&self) -> R<Value> {
        pending(M)
    }
    fn constellation(&self, _names: bool) -> R<Value> {
        pending(M)
    }
    fn export_labels(&self) -> R<Value> {
        pending(M)
    }
    /// The words for `kind` (day or away) since then, with the sessions in
    /// `leave_out` (ones a guest network reached) not in what is sent to be
    /// narrated.
    async fn narrate(&self, _kind: &str, _since: f64, _leave_out: &[String]) -> R<Value> {
        pending(M)
    }
    async fn project_detection(&self) -> R<Value> {
        pending(M)
    }
    async fn set_project_rule(&self, _dir: Value, _as: Value) -> R<Value> {
        pending(M)
    }
    async fn clear_project_rules(&self, _all: bool) -> R<Value> {
        pending(M)
    }
    async fn rescan_projects(&self) -> R<Value> {
        pending(M)
    }
    async fn codex_outline(&self) -> R<Value> {
        pending(M)
    }
    /// `state.askCodexAboutProjects(fingerprint, { decider })`, with the
    /// decision model when `via` is the decider.
    async fn ask_codex_about_projects(&self, _fingerprint: Value, _decider: bool) -> R<Value> {
        pending(M)
    }
    async fn forget_codex_picks(&self) -> R<Value> {
        pending(M)
    }
    fn identity_detection(&self) -> R<Value> {
        pending(M)
    }
    async fn name_identity(&self, _id: Value, _name: Value) -> R<Value> {
        pending(M)
    }
    async fn hide_identity(&self, _id: Value, _hidden: Value) -> R<Value> {
        pending(M)
    }
    async fn pin_identity(&self, _node: Value, _identity: Value) -> R<Value> {
        pending(M)
    }
    /// The rule for a project: which git email and GitHub push account it
    /// uses (`{ git, push: { login, host } }`); with neither, no rule.
    async fn set_identity_rule(&self, _project: Value, _rule: Value) -> R<Value> {
        pending(M)
    }
    async fn rescan_identities(&self) -> R<Value> {
        pending(M)
    }
    /// The project a folder is in, with its rule and the rule's check
    /// (`{ project: { id, name, path } | null, rule, check }`).
    fn identity_project(&self, _path: &str) -> R<Value> {
        pending(M)
    }
    fn summary(&self) -> R<Value> {
        pending(M)
    }
    /// A session's stats, None when its transcript can't be found.
    async fn session_stats(&self, _id: &str) -> R<Option<Value>> {
        pending(M)
    }
    async fn read_transcript(&self, _node: &Value, _cursor: Option<&str>, _limit: f64) -> R<Value> {
        pending(M)
    }
    async fn rename_session(&self, _node: Value, _title: Value) -> R<Value> {
        pending(M)
    }
    /// `state.live.noteHook(id, body)`, a Claude Code hook's event.
    fn note_hook(&self, _id: &str, _body: &Value) -> R<()> {
        pending(M)
    }
    /// `state.opencodeEvents.ingest(id, events, { cwd })`: what an OpenCode
    /// session's plugin reports. How many events it used.
    fn opencode_event(&self, _id: &str, _events: &Value, _cwd: Option<&str>) -> R<usize> {
        pending(M)
    }
    fn root_info(&self) -> R<Value> {
        pending(M)
    }
    async fn set_root(&self, _path: Value) -> R<Value> {
        pending(M)
    }
    /// The other roots you named beside the projects folder: `{ roots:
    /// [path] }`.
    fn roots(&self) -> R<Value> {
        pending(M)
    }
    /// The roots you name, in place of those before; each a folder that
    /// can be read. What they are then, and the map made again.
    async fn set_roots(&self, _roots: Value) -> R<Value> {
        pending(M)
    }
    /// The folder she named that a session was found in (`claude:<id>`), or
    /// None for the app's default folder or a session XenoNet doesn't know.
    /// Err for a session id found in more than one such folder.
    fn session_root(&self, _session: &str) -> R<Option<String>> {
        Ok(None)
    }
    /// Each folder an app is read from, its default one first (None), with
    /// the email its sign-in holds now, when it holds one.
    fn app_account_roots(&self, _app: &str) -> Vec<(Option<String>, Option<String>)> {
        Vec::new()
    }
    /// The folders each app is read from: its default one, those you named
    /// (`named`), and the ones its adapter proposes, which nothing reads
    /// until you name them.
    fn app_roots(&self) -> R<Value> {
        pending(M)
    }
    /// The folders you name for one app, in place of those before; each a
    /// folder that can be read, laid out as that app lays one out, or one
    /// named already. They are read, and one taken away is read no more, by
    /// the time this answers as `app_roots` does; the sessions of an app
    /// slow to list its own come to the map when its list does. Run it to its end once
    /// it's begun: the folders are saved before they are read.
    async fn set_app_roots(&self, _app: Value, _roots: Value) -> R<Value> {
        pending(M)
    }
    async fn check_root(&self, _path: Value) -> R<Value> {
        pending(M)
    }
    /// The live state's own simulations (needs-you, collision, stuck,
    /// turn-end, wiki-write, and clear's part), from server/index.js's
    /// simulate(): what it did, or None for no such session.
    fn simulate(&self, _kind: &str, _a: Option<String>, _b: Option<String>) -> R<Option<Value>> {
        pending(M)
    }
    /// Whether a live session waits on you now (Spotify's dip).
    fn someone_waits(&self, _now: f64) -> R<bool> {
        pending(M)
    }
    /// `state.refreshAfterChange()`, after a run an actor reported.
    async fn refresh_after_change(&self) -> R<()> {
        pending(M)
    }
    // ---------- what the other cores read of the map ----------

    /// The live sessions' ids, each with its last event (the engine's
    /// liveIds).
    fn live_ids(&self) -> R<Vec<(String, Value)>> {
        pending(M)
    }
    /// A live session as the engine reads it: `{ observed, lastEventAt,
    /// endedAt, status, needsYou (its kind), edits: [{ path, ts }] }`, the
    /// observed runs' too; None when it isn't live.
    fn live_info(&self, _id: &str, _now: f64) -> R<Option<Value>> {
        pending(M)
    }
    /// `!!state.observed?.live?.(id)`.
    fn observed_live(&self, _id: &str) -> R<bool> {
        pending(M)
    }
    /// `state.graph?.identities ?? []`.
    fn identities(&self) -> R<Vec<Value>> {
        pending(M)
    }
    /// mapOf's recentSession(): the live session on the map last at work,
    /// else the first session on the map.
    fn recent_session(&self) -> R<Option<String>> {
        pending(M)
    }
    /// The readers' health as the assistant's source reads it: `{ claude,
    /// codex, grok }`, each sourceOf(state.claudeSessions / codexThreads /
    /// grokSessions, the live tailer).
    fn assistant_sources(&self, _now: f64) -> R<Value> {
        pending(M)
    }
    /// How many times the map has been made: a cache keyed on the graph
    /// (mapOf's places and sessions) is good while this stays the same.
    fn graph_version(&self) -> u64 {
        0
    }
    /// The layout and identities a hub sends with this machine's map
    /// (store.getLayout, store.getIdentities), and the layout's ids under a
    /// prefix taken away (forgetLayout): how many went.
    fn forget_layout(&self, _prefix: &str) -> R<usize> {
        pending(M)
    }

    /// `state.start()`: the readers' first refresh and their watches.
    async fn start(&self) -> R<()> {
        pending(M)
    }
    fn stop(&self) {}
    /// `state.live.sessionCosts(now)`: each session's spend today, as
    /// `{ id, app, cost, tokens, unpriced }`, for what each actor's work
    /// cost (core/actors/spend.js).
    fn session_costs(&self, _now: f64) -> R<Vec<Value>> {
        pending(M)
    }
    /// `state.blocks.add(block, { source })`: a building block another part
    /// of XenoNet keeps (the engine's store, an observer, the hosts' file),
    /// listed with the map's in /api/health and the doctor. `health` gives
    /// `{ name, kind, state, since, lastOk, lastError, counters, budget }`.
    fn add_block(&self, _health: std::sync::Arc<dyn Fn() -> Value + Send + Sync>, _source: Option<String>) -> R<()> {
        pending(M)
    }
    /// `codexClient.request(method, params)`: a request of the Codex
    /// app-server the map's Codex reader runs (core/codex.js), shared as the
    /// JS shared it: the MCP catalog asks it `config/read` and
    /// `mcpServerStatus/list`.
    async fn codex_request(&self, _method: &str, _params: Value) -> R<Value> {
        pending(M)
    }
}

impl State for Pending {}
