// The routes with stand-ins for the cores, as the JS route tests have them
// (test/engine-routes.test.js, delivery-routes, workspace-routes,
// hosts-routes, environments, integrations-routes): the same cases, through
// the whole API's dispatch, with what each core was asked recorded.

#![expect(clippy::unwrap_used, reason = "a test fails where its helpers unwrap")]

use async_trait::async_trait;
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use xenonet_api::cores::{self, CoreError, Cores, Kind, R};
use xenonet_service::ctx::Ctx;
use xenonet_service::http::{Peer, Reply, Req};
use xenonet_service::routes::api;
use xenonet_service::server::answered;

const ME: &str = "claude:11111111-2222-3333-4444-555555555555";
const S: &str = "claude:0190d3e0-0000-7000-8000-000000000001";

/// Every core this file stands in for, recording what it was asked.
#[derive(Default)]
struct Fake {
    calls: Mutex<Vec<(String, Value)>>,
    check: Mutex<Value>,
    person: Mutex<Value>,
    window: Mutex<Value>,
    hook_out: Mutex<Option<Value>>,
    environment: Mutex<Value>,
    root_info: Value,
    /// The folders named for Claude Code.
    named_roots: Mutex<Vec<String>>,
    fail_send: Mutex<Option<String>>,
    fail_integration: Mutex<Option<CoreError>>,
    /// The events connect's own Claude Code hooks are there for.
    connected: Mutex<Vec<String>>,
    /// An actor's side: the verdict on its process, and what you allowed it.
    actor_verdict: Mutex<Value>,
    allowed: Mutex<Vec<&'static str>>,
}

impl Fake {
    fn new() -> Fake {
        let f = Fake { root_info: json!({ "path": "/Users/nova/Projects", "source": "default" }), ..Default::default() };
        *f.check.lock().unwrap() = json!({ "ok": true, "root": { "pid": 4242 } });
        *f.person.lock().unwrap() = json!({ "ok": true });
        *f.window.lock().unwrap() = json!({ "ok": true });
        *f.environment.lock().unwrap() = json!("trench");
        *f.actor_verdict.lock().unwrap() = json!({ "ok": true, "checked": true, "chain": [{ "pid": 50, "exe": "/home/nova/bin/wren" }] });
        f
    }
    fn note(&self, name: &str, args: Value) {
        self.calls.lock().unwrap().push((name.to_string(), args));
    }
    fn was(&self, name: &str) -> Vec<Value> {
        self.calls.lock().unwrap().iter().filter(|(n, _)| n == name).map(|(_, a)| a.clone()).collect()
    }
}

#[async_trait]
impl cores::Engine for Fake {
    async fn hook(&self, app: &str, event: Option<&str>, _body: &Value) -> R<Option<Value>> {
        self.note("hook", json!([app, event]));
        Ok(self.hook_out.lock().unwrap().clone())
    }
    async fn snapshot(&self) -> R<Value> {
        self.note("snapshot", json!([]));
        Ok(json!({ "agents": [] }))
    }
    async fn agents(&self) -> R<Value> {
        Ok(json!([{ "id": ME }]))
    }
    async fn who_has(&self, me: Option<&str>, path: &str) -> R<Value> {
        self.note("whoHas", json!([me, path]));
        Ok(json!([]))
    }
    async fn whoami(&self, _me: &str) -> R<Value> {
        Ok(json!({ "you": ME }))
    }
    async fn peers(&self, me: &str, scope: &str) -> R<Value> {
        self.note("peers", json!([me, { "scope": scope }]));
        Ok(json!([]))
    }
    async fn send(&self, me: &str, msg: Value, extra: Option<Value>) -> R<Value> {
        if let Some(e) = self.fail_send.lock().unwrap().clone() {
            return Err(CoreError::new(e));
        }
        self.note("send", json!([me, msg, extra.map(|e| e["envelope"]["auth"].clone())]));
        Ok(json!({ "id": 1 }))
    }
    async fn inbox(&self, me: &str, wait: Duration) -> R<Value> {
        self.note("inbox", json!([me, { "waitMs": wait.as_millis() as u64 }]));
        Ok(json!([]))
    }
    async fn claim(&self, me: &str, args: Value) -> R<Value> {
        self.note("claim", json!([me, args]));
        Ok(json!({ "claimed": [] }))
    }
    async fn release(&self, me: &str, paths: Value) -> R<Value> {
        self.note("release", json!([me, { "paths": paths }]));
        Ok(json!({ "released": 0 }))
    }
    async fn set_focus(&self, me: &str, text: Value) -> R<Value> {
        self.note("setFocus", json!([me, text]));
        Ok(json!({ "focus": "x" }))
    }
    fn touch(&self, me: &str, info: Value) -> R<()> {
        self.note("touch", json!([me, info]));
        Ok(())
    }
    async fn view(&self, _me: &str) -> R<Option<Value>> {
        Ok(Some(json!({ "title": "the session" })))
    }
    fn listening(&self) -> R<Vec<(String, Value)>> {
        Ok(vec![])
    }
}

#[async_trait]
impl cores::Connect for Fake {
    async fn preview(&self) -> R<Value> {
        Ok(json!({ "apps": [] }))
    }
    async fn apply(&self, apps: Value) -> R<Value> {
        self.note("apply", apps);
        Ok(json!({ "applied": true }))
    }
    async fn remove(&self, apps: Value) -> R<Value> {
        self.note("remove", apps);
        Ok(json!({ "removed": true }))
    }
    async fn remove_root(&self, app: &str, root: &str) -> R<Value> {
        self.note("removeRoot", json!([app, root]));
        Ok(json!({ "app": app, "root": root, "hooks": "removed" }))
    }
    async fn hook_connected(&self, event: &str) -> R<bool> {
        self.note("hookConnected", json!(event));
        Ok(self.connected.lock().unwrap().iter().any(|e| e == event))
    }
}

#[async_trait]
impl cores::Verify for Fake {
    async fn check(&self, _peer: Peer, id: &str, hook: bool) -> Value {
        self.note("check", json!([id, hook]));
        self.check.lock().unwrap().clone()
    }
    async fn person(&self, _peer: Peer) -> Value {
        self.note("person", json!([]));
        self.person.lock().unwrap().clone()
    }
    async fn window(&self, _peer: Peer) -> Value {
        self.window.lock().unwrap().clone()
    }
    async fn actor(&self, _peer: Peer, slug: &str, _product: Value, _pid: Value) -> Value {
        self.note("actor", json!(slug));
        self.actor_verdict.lock().unwrap().clone()
    }
}

/// Wren's token, one for an actor still waiting for you, and one XenoNet
/// doesn't know (made up, and split so the doctor's look for tokens left in
/// repos passes over this file).
fn token(which: char) -> String {
    format!("Bearer {}{}", concat!("xenonet_", "actor_"), which.to_string().repeat(64))
}

impl cores::Registration for Fake {
    fn authenticate(&self, token: &str) -> Value {
        match token.chars().last() {
            // What its token allows: the rights what you allowed it maps onto.
            Some('a') => {
                let allowed: Vec<String> = self.allowed.lock().unwrap().iter().map(ToString::to_string).collect();
                let allows: Vec<&str> = xenonet_actors::tokens::rights(&allowed).iter().map(|a| a.as_str()).collect();
                json!({ "ok": true, "id": "actor:wren", "slug": "wren", "state": "allowed", "allows": allows })
            }
            Some('b') => json!({ "ok": true, "id": "actor:kite", "slug": "kite", "state": "waiting" }),
            _ => json!({ "ok": false, "code": "bad-token", "error": "XenoNet doesn't know that token" }),
        }
    }
}

impl cores::Actors for Fake {
    fn info(&self, _id: &str) -> Option<Value> {
        Some(json!({ "name": "Wren", "product": null }))
    }
}

// Every body passes the schemas here, so a route's own checks are what
// the tests reach.
impl cores::Schemas for Fake {
    fn check(&self, _schema: &str, _value: &Value) -> Result<(), String> {
        Ok(())
    }
}

#[async_trait]
impl cores::Channels for Fake {
    async fn poll(&self, me: &str, wait: Duration) -> R<Value> {
        self.note("poll", json!([me, wait.as_millis() as u64]));
        Ok(json!([{ "id": 1, "text": "hi" }]))
    }
}

#[async_trait]
impl cores::State for Fake {
    fn note_hook(&self, id: &str, body: &Value) -> R<()> {
        self.note("noteHook", json!([id, body["hook_event_name"]]));
        Ok(())
    }
    fn opencode_event(&self, id: &str, events: &Value, cwd: Option<&str>) -> R<usize> {
        self.note("opencodeEvent", json!([id, events, cwd]));
        Ok(events.as_array().map_or(0, Vec::len))
    }
    fn root_info(&self) -> R<Value> {
        Ok(self.root_info.clone())
    }
    fn app_roots(&self) -> R<Value> {
        let named = self.named_roots.lock().unwrap().clone();
        let roots: Vec<Value> = std::iter::once(json!({ "root": null, "folder": "/h/.claude", "named": false }))
            .chain(named.iter().map(|r| json!({ "root": r, "folder": r, "named": true })))
            .collect();
        Ok(json!({ "apps": [{ "app": "claude", "name": "Claude Code", "roots": roots, "candidates": [] }] }))
    }
    async fn set_app_roots(&self, _app: Value, roots: Value) -> R<Value> {
        // Reading the folders takes a moment, in which the caller may go.
        tokio::task::yield_now().await;
        *self.named_roots.lock().unwrap() = roots.as_array().into_iter().flatten().filter_map(|r| r.as_str().map(str::to_string)).collect();
        self.app_roots()
    }
    async fn set_root(&self, path: Value) -> R<Value> {
        self.note("setRoot", path.clone());
        Ok(json!({ "path": if path.is_null() { json!("/Users/nova/Projects") } else { path }, "changed": true }))
    }
    async fn check_root(&self, path: Value) -> R<Value> {
        self.note("checkRoot", path.clone());
        Ok(json!({ "ok": true, "path": path }))
    }
    fn summary(&self) -> R<Value> {
        Ok(json!({
            "working": 2,
            "needsYou": [{ "id": S, "app": "claude", "title": "Rate-limit the API", "kind": "question", "text": "Per key?", "since": 2000 }],
            "review": 0, "stuck": [], "collisions": 0, "tpm": null, "url": "http://127.0.0.1:47841",
        }))
    }
}

impl cores::Policy for Fake {
    fn paused(&self) -> R<bool> {
        Ok(!self.was("setPaused").is_empty() && self.was("setPaused").last().unwrap() == &json!(true))
    }
    fn grants(&self) -> R<Value> {
        Ok(json!([]))
    }
    fn consent(&self) -> R<Value> {
        Ok(json!({}))
    }
    fn read_audit(&self, n: f64) -> R<Value> {
        Ok(json!({ "n": n }))
    }
    fn set_paused(&self, paused: bool) -> R<Value> {
        self.note("setPaused", json!(paused));
        Ok(json!({ "paused": paused }))
    }
    fn grant(&self, actor: &str, scope: &str, ttl: f64, _at_window: bool) -> R<Value> {
        if !scope.contains(':') {
            return Err(CoreError::new(format!("\"{scope}\" isn't a scope")));
        }
        self.note("grant", json!([actor, scope, ttl]));
        Ok(json!({ "ok": true }))
    }
    fn allow(&self, session: &str, remote: bool, ttl: f64) -> R<Value> {
        self.note("allow", json!([session, remote, ttl]));
        Ok(json!({ "until": 1 }))
    }
    fn disallow(&self, session: &str) -> R<()> {
        self.note("disallow", json!(session));
        Ok(())
    }
}

impl cores::Router for Fake {
    fn list(&self, _n: usize) -> R<Value> {
        Ok(json!([]))
    }
}

impl cores::Store for Fake {
    fn environment(&self) -> R<Value> {
        Ok(self.environment.lock().unwrap().clone())
    }
    fn set_environment(&self, id: &str) -> R<()> {
        *self.environment.lock().unwrap() = json!(id);
        Ok(())
    }
    fn checkouts(&self) -> R<Value> {
        Ok(json!({ "checkouts": [] }))
    }
    fn confirm_checkout(&self, id: &str) -> R<Value> {
        self.note("confirmCheckout", json!([id]));
        Ok(json!({ "id": id, "confirmed": true }))
    }
}

#[async_trait]
impl cores::Integrations for Fake {
    async fn call(&self, method: &str, args: Vec<Value>) -> R<Value> {
        if let Some(e) = self.fail_integration.lock().unwrap().clone() {
            return Err(e);
        }
        self.note(method, Value::Array(args));
        Ok(json!({ "name": method }))
    }
}

#[async_trait]
impl cores::Doctor for Fake {
    async fn check(&self, _fresh: bool, _by_hand: bool) -> R<Value> {
        self.note("doctor", json!("all"));
        Ok(json!({ "results": [] }))
    }
    async fn check_only(&self, only: Vec<String>, by_hand: bool) -> R<Value> {
        self.note("doctor", json!([only, by_hand]));
        Ok(json!({ "results": [] }))
    }
}

/// A service whose cores are this fake where it stands in, pending elsewhere.
fn service() -> (Arc<Ctx>, Arc<Fake>) {
    let f = Arc::new(Fake::new());
    let mut c = Cores::pending(true, true);
    xenonet_service::serve::wire_root(&mut c);
    c.engine = f.clone();
    c.connect = f.clone();
    c.verify = f.clone();
    c.channels = f.clone();
    c.state = f.clone();
    c.policy = f.clone();
    c.router = f.clone();
    c.store = f.clone();
    c.integrations = f.clone();
    c.doctor = f.clone();
    (Ctx::for_tests(c), f)
}

/// The same, with actors on: tokens, their processes and what you allowed.
fn with_actors() -> (Arc<Ctx>, Arc<Fake>) {
    let f = Arc::new(Fake::new());
    let mut c = Cores::pending(true, false);
    xenonet_service::serve::wire_root(&mut c);
    c.engine = f.clone();
    c.verify = f.clone();
    c.policy = f.clone();
    c.registration = Some(f.clone());
    c.actors = Some(f.clone());
    c.schemas = f.clone();
    (Ctx::for_tests(c), f)
}

/// A request as a program of this account sends it: with the API's
/// credential from its file, unless it brings one of its own (the window's
/// key, an actor's token, the tray's key).
fn local(ctx: &Ctx, mut req: Req) -> Req {
    let own = ["x-xenonet-window", "authorization", "x-xenonet-credential", "x-xenonet-tray"];
    if !req.headers.iter().any(|(k, _)| own.contains(&k.as_str())) {
        req.headers.push(("x-xenonet-credential".into(), ctx.api_key.reveal().to_string()));
    }
    req
}

async fn go(ctx: &Arc<Ctx>, method: &str, path: &str, headers: &[(&str, &str)], body: Option<Value>) -> Reply {
    let text = body.map(|b| b.to_string());
    let answer = api(ctx, local(ctx, Req::fake(method, path, headers, text.as_deref()))).await;
    answered(ctx, method, path, answer)
}

fn status_error(r: &Reply) -> (u16, Value) {
    (r.status, r.body_json()["error"].clone())
}

const AGENT: (&str, &str) = ("x-xenonet-agent", ME);

// ---------- test/engine-routes.test.js ----------

#[tokio::test]
async fn codex_hooks_go_to_the_engine_checked_against_the_asking_process() {
    let (ctx, f) = service();
    assert_eq!(go(&ctx, "POST", "/api/hook/codex", &[], Some(json!({}))).await.status, 204, "nothing to say");
    assert!(f.was("check").is_empty(), "no session, nothing to check");
    *f.hook_out.lock().unwrap() = Some(json!({ "hookSpecificOutput": { "additionalContext": "hi" } }));
    let r = go(&ctx, "POST", "/api/hook/codex", &[], Some(json!({ "session_id": "t1", "hook_event_name": "SessionStart" }))).await;
    assert_eq!((r.status, r.body_json()["hookSpecificOutput"]["additionalContext"].clone()), (200, json!("hi")));
    assert_eq!(f.was("check")[0], json!(["codex:t1", true]));
    assert_eq!(f.was("hook")[1], json!(["codex", "SessionStart"]));
    *f.check.lock().unwrap() = json!({ "ok": false, "reason": "that's another process's session" });
    let r = go(&ctx, "POST", "/api/hook/codex", &[], Some(json!({ "session_id": "t1" }))).await;
    assert_eq!(status_error(&r), (403, json!("that's another process's session")));
    assert_eq!(f.was("hook").len(), 2, "not a third time");
}

#[tokio::test]
async fn the_console_and_the_commands_reads() {
    let (ctx, f) = service();
    assert_eq!(go(&ctx, "GET", "/api/engine/state", &[], None).await.body_json(), json!({ "agents": [] }));
    assert_eq!(go(&ctx, "GET", "/api/engine/agents", &[], None).await.body_json(), json!([{ "id": ME }]));
    assert_eq!(go(&ctx, "GET", "/api/engine/who?path=src/a.js", &[], None).await.status, 400, "a relative path");
    assert_eq!(go(&ctx, "GET", "/api/engine/who?path=/repo/src/a.js", &[], None).await.status, 200);
    assert_eq!(f.was("whoHas")[0], json!([null, "/repo/src/a.js"]));
    assert_eq!(go(&ctx, "GET", "/api/engine/whoami", &[], None).await.status, 404, "agents' calls are posts");
    assert_eq!(go(&ctx, "POST", "/api/engine/nope", &[AGENT], None).await.status, 404);
}

#[tokio::test]
async fn the_doctor_runs_only_the_checks_asked_for() {
    let (ctx, f) = service();
    assert_eq!(go(&ctx, "POST", "/api/doctor", &[], None).await.status, 200, "the page posts no body");
    assert_eq!(go(&ctx, "POST", "/api/doctor", &[], Some(json!({}))).await.status, 200);
    assert_eq!(go(&ctx, "POST", "/api/doctor", &[], Some(json!({ "only": ["service", "system.git"] }))).await.status, 200);
    assert_eq!(f.was("doctor"), [json!("all"), json!("all"), json!([["service", "system.git"], true])]);
}

#[tokio::test]
async fn connecting_agents_is_for_people_only() {
    let (ctx, f) = service();
    assert_eq!(go(&ctx, "GET", "/api/engine/connect", &[], None).await.body_json(), json!({ "apps": [] }));
    assert_eq!(go(&ctx, "POST", "/api/engine/connect", &[], Some(json!({ "apps": ["claude"] }))).await.body_json(), json!({ "applied": true }));
    assert_eq!(f.was("apply")[0], json!(["claude"]));
    assert_eq!(go(&ctx, "DELETE", "/api/engine/connect", &[], None).await.body_json(), json!({ "removed": true }));
    *f.person.lock().unwrap() = json!({ "ok": false, "reason": "an agent is asking" });
    let r = go(&ctx, "POST", "/api/engine/connect", &[], Some(json!({ "apps": ["claude"] }))).await;
    assert_eq!(status_error(&r), (403, json!("an agent is asking")));
    assert_eq!(f.was("apply").len(), 1);
    let r = go(&ctx, "POST", "/api/engine/connect", &[("authorization", "Bearer x")], None).await;
    assert_eq!((r.status, r.body_json()["code"].clone()), (403, json!("yours")), "never an actor");
}

#[tokio::test]
async fn an_agents_calls_say_who_it_is_are_checked_and_note_that_its_in_touch() {
    let (ctx, f) = service();
    assert_eq!(go(&ctx, "POST", "/api/engine/whoami", &[], Some(json!({}))).await.status, 400, "no agent named");
    assert_eq!(go(&ctx, "POST", "/api/engine/whoami", &[("x-xenonet-agent", "someone")], None).await.status, 400);
    let r = go(&ctx, "POST", "/api/engine/whoami", &[AGENT], Some(json!({ "cwd": "/repo", "pid": 7 }))).await;
    assert_eq!(r.body_json(), json!({ "you": ME }));
    assert_eq!(f.was("touch")[0], json!([ME, { "app": "claude", "cwd": "/repo", "via": "mcp", "pid": 4242 }]), "the pid XenoNet saw, not the one claimed");
    *f.check.lock().unwrap() = json!({ "ok": true });
    go(&ctx, "POST", "/api/engine/focus", &[AGENT], Some(json!({ "text": "tests", "cwd": 3, "pid": "7" }))).await;
    assert_eq!(f.was("touch")[1][1], json!({ "app": "claude", "cwd": null, "via": "mcp", "pid": 7 }));
    assert_eq!(f.was("setFocus")[0], json!([ME, "tests"]));
    *f.check.lock().unwrap() = json!({ "ok": false, "reason": "not you" });
    let r = go(&ctx, "POST", "/api/engine/send", &[AGENT], Some(json!({ "to": "all", "text": "hi" }))).await;
    assert_eq!(status_error(&r), (403, json!("not you")));
    assert_eq!(f.was("send"), Vec::<Value>::new());
}

#[tokio::test]
async fn an_opencode_sessions_plugin_reports_as_that_session_and_no_other() {
    let (ctx, f) = service();
    let oc = ("x-xenonet-agent", "opencode:ses-abc123");
    let events = json!([{ "type": "status", "state": "busy" }, { "type": "from-the-future" }]);
    let r = go(&ctx, "POST", "/api/engine/opencode-event", &[oc], Some(json!({ "events": events, "cwd": "/w/atlas", "pid": 9 }))).await;
    assert_eq!((r.status, r.body_json()), (200, json!({ "used": 2 })));
    assert_eq!(f.was("opencodeEvent")[0], json!(["opencode:ses-abc123", events, "/w/atlas"]));
    assert_eq!(f.was("touch")[0][0], json!("opencode:ses-abc123"), "it counts as in touch, as its tools do");
    let r = go(&ctx, "POST", "/api/engine/opencode-event", &[AGENT], Some(json!({ "events": events }))).await;
    assert_eq!(status_error(&r), (400, json!("only an OpenCode session reports these")));
    assert_eq!(f.was("opencodeEvent").len(), 1, "a Claude Code session's isn't taken");
}

#[tokio::test]
async fn each_of_an_agents_tools_reaches_the_engine_with_what_it_needs() {
    let (ctx, f) = service();
    for (op, body) in [
        ("peers", json!({ "scope": "machine" })),
        ("peers", json!({ "scope": "galaxy" })),
        ("who-has", json!({ "path": "src/a.js" })),
        ("send", json!({ "to": "repo", "text": "hi", "replyTo": 3 })),
        ("inbox", json!({ "waitSeconds": 500 })),
        ("inbox", json!({})),
        ("claim", json!({ "paths": ["src/"], "note": "refactor", "minutes": 30 })),
        ("release", json!({ "paths": [] })),
        ("release", json!({ "paths": ["src/"] })),
    ] {
        assert_eq!(go(&ctx, "POST", &format!("/api/engine/{op}"), &[AGENT], Some(body)).await.status, 200, "{op}");
    }
    let scopes: Vec<Value> = f.was("peers").iter().map(|c| c[1].clone()).collect();
    assert_eq!(scopes, vec![json!({ "scope": "machine" }), json!({ "scope": "repo" })]);
    assert_eq!(f.was("whoHas")[0], json!([ME, "src/a.js"]));
    assert_eq!(f.was("send")[0][1], json!({ "to": "repo", "text": "hi", "replyTo": 3 }));
    // The envelope says how XenoNet knew: the session's own process.
    assert_eq!(f.was("send")[0][2]["method"], json!("session"));
    assert_eq!(f.was("inbox")[0][1], json!({ "waitMs": 120000 }), "two minutes at most");
    assert_eq!(f.was("inbox")[1][1], json!({ "waitMs": 0 }), "no wait unless it asks for one");
    assert_eq!(f.was("claim")[0][1], json!({ "paths": ["src/"], "note": "refactor", "minutes": 30 }));
    let released: Vec<Value> = f.was("release").iter().map(|c| c[1].clone()).collect();
    assert_eq!(released, vec![json!({ "paths": null }), json!({ "paths": ["src/"] })]);
}

#[tokio::test]
async fn an_error_from_the_engine_is_the_callers_to_read() {
    let (ctx, f) = service();
    *f.fail_send.lock().unwrap() = Some("the message is empty".into());
    let r = go(&ctx, "POST", "/api/engine/send", &[AGENT], None).await;
    assert_eq!(status_error(&r), (400, json!("the message is empty")));
}

#[tokio::test]
async fn a_token_goes_in_the_header_never_in_a_url() {
    let (ctx, _) = service();
    let r = go(&ctx, "POST", "/api/engine/whoami?token=abc", &[AGENT], None).await;
    assert_eq!((r.status, r.body_json()["code"].clone()), (400, json!("bad-request")));
    let r = go(&ctx, "GET", "/api/actors?x=xenonet_actor_00", &[], None).await;
    assert_eq!(r.status, 400);
}

#[tokio::test]
async fn an_actors_calls_need_its_token_its_own_process_and_what_you_allowed_it() {
    let (ctx, f) = with_actors();
    let wren = token('a');
    let as_wren: [(&str, &str); 1] = [("authorization", &wren)];
    let code = |r: &Reply| (r.status, r.body_json()["code"].clone(), r.body_json()["error"].clone());
    // Reading needs no capability; sending and claiming do.
    assert_eq!(go(&ctx, "POST", "/api/engine/whoami", &as_wren, Some(json!({}))).await.body_json(), json!({ "you": ME }));
    assert_eq!(go(&ctx, "POST", "/api/engine/peers", &as_wren, Some(json!({}))).await.status, 200);
    let r = go(&ctx, "POST", "/api/engine/send", &as_wren, Some(json!({ "to": "repo", "text": "hi" }))).await;
    assert_eq!(code(&r), (403, json!("not-allowed"), json!("send needs the message-agents capability, which this actor wasn't allowed")));
    let r = go(&ctx, "POST", "/api/engine/claim", &as_wren, Some(json!({ "paths": ["src/"] }))).await;
    assert_eq!(code(&r), (403, json!("not-allowed"), json!("claim needs the edit-repos capability, which this actor wasn't allowed")));
    assert!(f.was("send").is_empty() && f.was("claim").is_empty());
    f.allowed.lock().unwrap().extend(["message-agents", "edit-repos"]);
    assert_eq!(go(&ctx, "POST", "/api/engine/claim", &as_wren, Some(json!({ "paths": ["src/"] }))).await.status, 200);
    // Its claim goes to the engine with its own token, which decides it in
    // each project its paths are in; a token in the body never does.
    assert_eq!(f.was("claim")[0], json!(["actor:wren", { "paths": ["src/"], "token": wren.trim_start_matches("Bearer ") }]));
    go(&ctx, "POST", "/api/engine/claim", &as_wren, Some(json!({ "paths": ["src/"], "token": "xenonet_actor_forged" }))).await;
    assert_eq!(f.was("claim")[1][1]["token"], json!(wren.trim_start_matches("Bearer ")), "the route's, never the body's");
    // A send says how XenoNet knew who sent it: the token, from a process it checked.
    assert_eq!(go(&ctx, "POST", "/api/engine/send", &as_wren, Some(json!({ "to": "claude:x", "text": "hi" }))).await.status, 200);
    assert_eq!(f.was("send")[0], json!(["actor:wren", { "to": "claude:x", "text": "hi" }, { "method": "token", "process": "checked", "attestation": "process-checked" }]));
    // Six messages an hour to a repo or to all, sixty in all.
    for i in 0..6 {
        assert_eq!(go(&ctx, "POST", "/api/engine/send", &as_wren, Some(json!({ "to": "all", "text": format!("all {i}") }))).await.status, 200);
    }
    let r = go(&ctx, "POST", "/api/engine/send", &as_wren, Some(json!({ "to": "repo", "text": "one more" }))).await;
    assert_eq!(code(&r), (429, json!("too-many"), json!("an actor sends at most 6 messages an hour to a repo or to all")));
    assert!(r.header("retry-after").is_some());
    for i in 0..53 {
        assert_eq!(go(&ctx, "POST", "/api/engine/send", &as_wren, Some(json!({ "to": "claude:x", "text": format!("{i}") }))).await.status, 200, "{i}");
    }
    let r = go(&ctx, "POST", "/api/engine/send", &as_wren, Some(json!({ "to": "claude:x", "text": "sixty-one" }))).await;
    assert_eq!(code(&r), (429, json!("too-many"), json!("an actor sends at most 60 messages an hour")));
    assert_eq!(f.was("send").len(), 60);
    // Its focus is an event on the feed: 120 at once at most.
    for i in 0..120 {
        assert_eq!(go(&ctx, "POST", "/api/engine/focus", &as_wren, Some(json!({ "text": format!("{i}") }))).await.status, 200, "{i}");
    }
    assert_eq!(go(&ctx, "POST", "/api/engine/focus", &as_wren, Some(json!({ "text": "again" }))).await.status, 429);
    // What it sends has to be JSON, and small.
    let r = api(&ctx, local(&ctx, Req::fake("POST", "/api/engine/whoami", &as_wren, Some("{")))).await;
    assert_eq!(code(&answered(&ctx, "POST", "/api/engine/whoami", r)), (400, json!("bad-request"), json!("that body isn't JSON")));
    let big = json!({ "text": "x".repeat(17 << 10) });
    assert_eq!(code(&go(&ctx, "POST", "/api/engine/whoami", &as_wren, Some(big)).await), (413, json!("too-big"), json!("that body is over the size this route takes")));
    // Only from its own processes, only once you've allowed it, only with
    // a token XenoNet knows, and as an actor or a session, never both.
    *f.actor_verdict.lock().unwrap() = json!({ "ok": false, "checked": true, "reason": "the pid it names has to be the calling process or one of its parents" });
    let r = go(&ctx, "POST", "/api/engine/whoami", &as_wren, Some(json!({}))).await;
    assert_eq!(code(&r), (403, json!("wrong-process"), json!("the pid it names has to be the calling process or one of its parents")));
    let kite = token('b');
    let r = go(&ctx, "POST", "/api/engine/whoami", &[("authorization", &kite)], Some(json!({}))).await;
    assert_eq!(code(&r).0, 403);
    assert_eq!(code(&r).1, json!("waiting"));
    let unknown = token('c');
    let r = go(&ctx, "POST", "/api/engine/whoami", &[("authorization", &unknown)], Some(json!({}))).await;
    assert_eq!((code(&r).0, code(&r).1, r.header("www-authenticate")), (401, json!("bad-token"), Some("Bearer realm=\"xenonet\", error=\"invalid_token\"")));
    let r = go(&ctx, "POST", "/api/engine/whoami", &[("authorization", "Basic d3Jlbg==")], Some(json!({}))).await;
    assert_eq!(code(&r).1, json!("no-token"));
    let r = go(&ctx, "POST", "/api/engine/whoami", &[("authorization", &wren), AGENT], Some(json!({}))).await;
    assert_eq!(code(&r), (400, json!("bad-request"), json!("a caller is a session or an actor, never both, so send x-xenonet-agent or a token, not both")));
    // A Claude Code channel is a session's alone.
    assert_eq!(go(&ctx, "POST", "/api/engine/channel", &as_wren, Some(json!({}))).await.status, 404);
}

// A checkout joins a project that has one only by the person's word at the
// window (docs/design/direction.md, phase 4's revision 3): never the file's
// credential (an agent on this account reads it), an actor or a program run
// in XenoNet.
#[tokio::test]
async fn a_checkout_is_confirmed_in_its_project_from_the_window_alone() {
    let (ctx, f) = service();
    let key = ctx.window_key.reveal().to_string();
    let p = "/api/checkouts/chk_x/confirm";
    let code = |r: &Reply| (r.status, r.body_json()["code"].clone());
    assert_eq!(code(&go(&ctx, "POST", p, &[], None).await), (403, json!("yours")), "the file's credential");
    assert_eq!(code(&go(&ctx, "POST", p, &[AGENT], None).await), (403, json!("yours")), "a session");
    assert_eq!(go(&ctx, "POST", p, &[("x-xenonet-window", "not-its-key")], None).await.status, 401);
    *f.window.lock().unwrap() = json!({ "ok": false, "reason": "it came from a program run in XenoNet" });
    assert_eq!(code(&go(&ctx, "POST", p, &[("x-xenonet-window", &key)], None).await), (403, json!("yours")), "not the window's own process");
    assert!(f.was("confirmCheckout").is_empty(), "none of those confirmed it");
    *f.window.lock().unwrap() = json!({ "ok": true });
    let r = go(&ctx, "POST", p, &[("x-xenonet-window", &key)], None).await;
    assert_eq!((r.status, r.body_json()["confirmed"].clone()), (200, json!(true)));
    assert_eq!(f.was("confirmCheckout"), vec![json!(["chk_x"])]);
    assert_eq!(go(&ctx, "GET", "/api/checkouts", &[], None).await.body_json(), json!({ "checkouts": [] }), "looking is any local surface's");
}

#[tokio::test]
async fn managing_actors_is_the_windows_or_yours_never_an_actors() {
    let (ctx, f) = with_actors();
    let key = ctx.window_key.reveal().to_string();
    let wren = token('a');
    let code = |r: &Reply| (r.status, r.body_json()["code"].clone(), r.body_json()["error"].clone());
    // The window's own: with its key, no token, from its own process.
    let no_key = json!("this is for XenoNet's own window, and the request didn't come with its key");
    let in_xenonet = "this is for XenoNet's own window, and it came from a program run in XenoNet";
    for (m, p) in [
        ("POST", "/api/actors"),
        ("GET", "/api/actors/requests"),
        ("GET", "/api/actors/tokens"),
        ("POST", "/api/actors/requests/r1"),
        ("POST", "/api/actors/wren/token"),
        ("POST", "/api/actors/wren/gateway"),
        ("PUT", "/api/actors/wren/wake"),
        ("POST", "/api/actors/you"),
        ("DELETE", "/api/actors/you"),
    ] {
        let at = format!("{m} {p}");
        assert_eq!(code(&go(&ctx, m, p, &[], Some(json!({}))).await), (403, json!("yours"), no_key.clone()), "{at}");
        // A key that isn't the window's is no credential at all.
        assert_eq!(go(&ctx, m, p, &[("x-xenonet-window", "not-its-key")], Some(json!({}))).await.status, 401, "{at}");
        let both = [("x-xenonet-window", key.as_str()), ("authorization", wren.as_str())];
        assert_eq!(code(&go(&ctx, m, p, &both, Some(json!({}))).await), (403, json!("yours"), json!("this is for XenoNet's own window, and an actor can't do it")), "{at}");
        *f.window.lock().unwrap() = json!({ "ok": false, "reason": in_xenonet });
        assert_eq!(code(&go(&ctx, m, p, &[("x-xenonet-window", &key)], Some(json!({}))).await), (403, json!("yours"), json!(in_xenonet)), "{at}");
        *f.window.lock().unwrap() = json!({ "ok": true });
        assert_ne!(go(&ctx, m, p, &[("x-xenonet-window", &key)], Some(json!({}))).await.status, 403, "{at}: the window's own gets past");
    }
    // Yours: from the window, or your own terminal, never an actor.
    let under_codex = "this is yours to do, and it came from under a Codex process; run it in your own terminal or in XenoNet";
    for (m, p) in [
        ("DELETE", "/api/actors/wren"),
        ("DELETE", "/api/actors/wren/gateway"),
        ("GET", "/api/actors/wakes"),
        ("POST", "/api/actors/wren/wake/test"),
        ("DELETE", "/api/actors/wren/wake"),
    ] {
        let at = format!("{m} {p}");
        assert_eq!(code(&go(&ctx, m, p, &[("authorization", &wren)], None).await), (403, json!("yours"), json!("this is yours to do, and an actor can't do it")), "{at}");
        assert_eq!(go(&ctx, m, p, &[("x-xenonet-window", "not-its-key")], None).await.status, 401, "{at}: a key that isn't the window's is none");
        *f.person.lock().unwrap() = json!({ "ok": false, "reason": under_codex });
        assert_eq!(code(&go(&ctx, m, p, &[], None).await), (403, json!("yours"), json!(under_codex)), "{at}");
        *f.person.lock().unwrap() = json!({ "ok": true });
        assert_ne!(go(&ctx, m, p, &[], None).await.status, 403, "{at}: from your terminal");
        assert_ne!(go(&ctx, m, p, &[("x-xenonet-window", &key)], None).await.status, 403, "{at}: from the window");
    }
    // An actor registers no actors and asks for no gateway token; a
    // program asking for either is held to its process.
    let r = go(&ctx, "POST", "/api/actors/register", &[("authorization", &wren)], Some(json!({}))).await;
    assert_eq!(code(&r), (403, json!("not-allowed"), json!("an actor can't register actors: that's for you, in XenoNet's window or your own terminal")));
    assert_eq!(code(&go(&ctx, "POST", "/api/actors/register", &[], Some(json!({}))).await).1, json!("wrong-process"));
    let r = go(&ctx, "POST", "/api/actors/wren/gateway/ask", &[("authorization", &wren)], Some(json!({}))).await;
    assert_eq!(code(&r).1, json!("not-allowed"));
    assert_eq!(code(&go(&ctx, "POST", "/api/actors/wren/gateway/ask", &[], Some(json!({}))).await).1, json!("wrong-process"));
    assert_eq!(go(&ctx, "POST", "/api/actors/%20not%20a%20slug/gateway/ask", &[], Some(json!({}))).await.status, 404);
}

/// What the console writes: clearing an alert, opening a session in its app,
/// handing one off, moving the map about. An agent that reads the file's
/// credential does none of it.
#[tokio::test]
async fn the_consoles_own_writes_are_the_windows_or_yours() {
    let (ctx, f) = service();
    let key = ctx.window_key.reveal().to_string();
    let writes = [("POST", "/api/ack"), ("POST", "/api/open"), ("POST", "/api/handoff"), ("POST", "/api/layout"), ("DELETE", "/api/layout")];
    *f.person.lock().unwrap() = json!({ "ok": false, "reason": "it came from under a Claude Code process" });
    for (m, p) in writes {
        for with in [&[][..], &[AGENT][..]] {
            let r = go(&ctx, m, p, with, Some(json!({}))).await;
            assert_eq!((r.status, r.body_json()["code"].clone()), (403, json!("yours")), "{m} {p}: {}", r.body_json());
        }
        assert_ne!(go(&ctx, m, p, &[("x-xenonet-window", &key)], Some(json!({}))).await.status, 403, "{m} {p}: the window");
    }
    *f.person.lock().unwrap() = json!({ "ok": true });
    for (m, p) in writes {
        assert_ne!(go(&ctx, m, p, &[], Some(json!({}))).await.status, 403, "{m} {p}: from your terminal");
    }
}

/// A token opens no row that doesn't list actors, alone or beside another
/// credential: not the map, nor your record, nor opening a session.
#[tokio::test]
async fn an_actors_token_opens_only_the_rows_that_list_actors() {
    use xenonet_http::routes::rules::{Who, RULES};
    let (ctx, _) = with_actors();
    let wren = token('a');
    let file = ctx.api_key.reveal().to_string();
    let open = |w: &Who| matches!(w, Who::Open(_) | Who::Program | Who::Hook);
    let mut seen = 0;
    for row in RULES.iter().filter(|r| !r.who.contains(&Who::Actor) && !r.who.iter().any(open)) {
        let method = if row.method == "*" { "GET" } else { row.method };
        let path = row.path.replace("**", "x/y").replace('*', "x");
        for with in [&[("authorization", wren.as_str())][..], &[("authorization", wren.as_str()), ("x-xenonet-credential", file.as_str())]] {
            // Straight to the API: `go` would add the file's credential.
            let r = answered(&ctx, method, &path, api(&ctx, Req::fake(method, &path, with, Some("{}"))).await);
            // 503: a layer that's off here answers so to anyone.
            assert!(r.status == 403 || r.status == 503, "{method} {path}: {} {}", r.status, r.body_json());
        }
        seen += 1;
    }
    assert!(seen > 100, "the table was walked: {seen}");
    let r = go(&ctx, "GET", "/api/graph", &[("authorization", &wren)], None).await;
    assert_eq!((r.status, r.body_json()["code"].clone()), (403, json!("not-allowed")));
    // The control: its own route takes it.
    assert_ne!(go(&ctx, "GET", "/api/actors/me", &[("authorization", &wren)], None).await.status, 403);
}

#[tokio::test]
async fn an_actor_reports_only_as_itself_from_its_own_process_and_within_its_rates() {
    let (ctx, f) = with_actors();
    let (wren, kite) = (token('a'), token('b'));
    let as_wren: [(&str, &str); 1] = [("authorization", &wren)];
    let code = |r: &Reply| (r.status, r.body_json()["code"].clone(), r.body_json()["error"].clone());
    // A heartbeat is only a heartbeat.
    for (k, to) in [("events", "events"), ("targets", "targets"), ("remove", "targets"), ("replace", "targets")] {
        let r = go(&ctx, "POST", "/api/actors/heartbeat", &as_wren, Some(json!({ k: [] }))).await;
        assert_eq!(code(&r), (400, json!("bad-request"), json!(format!("{k} go to POST /api/actors/{to}, not to a heartbeat"))));
    }
    // Two a second per instance, at most.
    for _ in 0..2 {
        assert_ne!(go(&ctx, "POST", "/api/actors/heartbeat", &as_wren, Some(json!({}))).await.status, 429);
    }
    let r = go(&ctx, "POST", "/api/actors/heartbeat", &as_wren, Some(json!({}))).await;
    assert_eq!((r.status, r.header("retry-after")), (429, Some("1")));
    assert_ne!(go(&ctx, "POST", "/api/actors/heartbeat", &as_wren, Some(json!({ "instance": "phone" }))).await.status, 429, "another instance has its own");
    // Events and targets come as lists, of a bounded size.
    let r = go(&ctx, "POST", "/api/actors/events", &as_wren, Some(json!({ "events": vec![json!({}); 51] }))).await;
    assert_eq!(code(&r), (413, json!("too-big"), json!("50 events a call at most")));
    assert_eq!(code(&go(&ctx, "POST", "/api/actors/events", &as_wren, Some(json!({ "events": 5 }))).await).2, json!("events is a list of what it did"));
    assert_eq!(code(&go(&ctx, "POST", "/api/actors/targets", &as_wren, Some(json!({ "targets": "src" }))).await).2, json!("targets is a list"));
    assert_eq!(code(&go(&ctx, "POST", "/api/actors/targets", &as_wren, Some(json!({ "remove": {} }))).await).2, json!("remove is a list"));
    assert_eq!(code(&go(&ctx, "POST", "/api/actors/heartbeat", &as_wren, Some(json!([]))).await).2, json!("the body is a JSON object"));
    // One still waiting for you may ask how it stands, and nothing else.
    assert_ne!(go(&ctx, "GET", "/api/actors/me", &[("authorization", &kite)], None).await.status, 403);
    for (m, p) in
        [("POST", "/api/actors/heartbeat"), ("POST", "/api/actors/events"), ("POST", "/api/actors/targets"), ("DELETE", "/api/actors/me"), ("GET", "/api/actors/me/stream")]
    {
        assert_eq!(code(&go(&ctx, m, p, &[("authorization", &kite)], Some(json!({}))).await).1, json!("waiting"), "{m} {p}");
    }
    // And each comes from the actor's own processes.
    *f.actor_verdict.lock().unwrap() =
        json!({ "ok": false, "checked": true, "reason": "an actor's token doesn't work from under a session, and this came from under a Codex process" });
    for (m, p) in [
        ("GET", "/api/actors/me"),
        ("POST", "/api/actors/heartbeat"),
        ("POST", "/api/actors/events"),
        ("POST", "/api/actors/targets"),
        ("DELETE", "/api/actors/me"),
        ("GET", "/api/actors/me/stream"),
    ] {
        let body = match (m, p) {
            ("POST", "/api/actors/heartbeat") => Some(json!({})),
            ("POST", _) => Some(json!({ "events": [], "targets": [] })),
            _ => None,
        };
        assert_eq!(code(&go(&ctx, m, p, &as_wren, body).await).1, json!("wrong-process"), "{m} {p}");
    }
    assert_eq!(code(&go(&ctx, "GET", "/api/actors/me/stream", &[], None).await).1, json!("no-token"));
}

#[tokio::test]
async fn remote_access_narrows_from_your_terminal_and_widens_only_from_the_window() {
    let f = Arc::new(Fake::new());
    let mut c = Cores::pending(true, true);
    xenonet_service::serve::wire_root(&mut c);
    c.verify = f.clone();
    let ctx = Ctx::for_tests(c);
    let key = ctx.window_key.reveal().to_string();
    let wren = token('a');
    let grant = "gr_0123456789abcdef01234567";
    let code = |r: &Reply| (r.status, r.body_json()["code"].clone(), r.body_json()["error"].clone());
    let at = |p: &str| p.replace("GRANT", grant);
    // What narrows it, or only reads it: yours, from your terminal too.
    let under_codex = "this is yours to do, and it came from under a Codex process; run it in your own terminal or in XenoNet";
    for (m, p) in [
        ("GET", "/api/assistant"),
        ("GET", "/api/assistant/places"),
        ("GET", "/api/assistant/audit"),
        ("GET", "/api/assistant/tunnels"),
        ("POST", "/api/assistant/disable"),
        ("POST", "/api/assistant/GRANT/revoke"),
        ("POST", "/api/assistant/GRANT/tunnel/stop"),
        ("POST", "/api/assistant/GRANT/tunnel/forget"),
    ] {
        let p = at(p);
        assert_eq!(
            code(&go(&ctx, m, &p, &[("authorization", &wren)], Some(json!({}))).await),
            (403, json!("yours"), json!("this is yours to do, and an actor can't do it")),
            "{m} {p}"
        );
        *f.person.lock().unwrap() = json!({ "ok": false, "reason": under_codex });
        assert_eq!(code(&go(&ctx, m, &p, &[], Some(json!({}))).await), (403, json!("yours"), json!(under_codex)), "{m} {p}");
        *f.person.lock().unwrap() = json!({ "ok": true });
        assert_ne!(go(&ctx, m, &p, &[], Some(json!({}))).await.status, 403, "{m} {p}: from your terminal");
        assert_ne!(go(&ctx, m, &p, &[("x-xenonet-window", &key)], Some(json!({}))).await.status, 403, "{m} {p}: from the window");
    }
    // What widens it: the window's alone, never your terminal or an actor.
    let no_key = json!("this is for XenoNet's own window, and the request didn't come with its key");
    for (m, p) in [
        ("POST", "/api/assistant/enable"),
        ("POST", "/api/assistant/preview"),
        ("POST", "/api/assistant/pair"),
        ("POST", "/api/assistant/GRANT"),
        ("POST", "/api/assistant/GRANT/rotate"),
        ("POST", "/api/assistant/GRANT/tunnel"),
        ("POST", "/api/assistant/GRANT/tunnel/key"),
        ("POST", "/api/assistant/GRANT/tunnel/start"),
        ("POST", "/api/assistant/GRANT/tunnel/check"),
    ] {
        let p = at(p);
        assert_eq!(code(&go(&ctx, m, &p, &[], Some(json!({}))).await), (403, json!("yours"), no_key.clone()), "{m} {p}: your terminal");
        let both = [("x-xenonet-window", key.as_str()), ("authorization", wren.as_str())];
        assert_eq!(code(&go(&ctx, m, &p, &both, Some(json!({}))).await).1, json!("yours"), "{m} {p}: an actor");
        assert_ne!(go(&ctx, m, &p, &[("x-xenonet-window", &key)], Some(json!({}))).await.status, 403, "{m} {p}: the window");
    }
    // A grant is named by its id alone.
    for p in ["/api/assistant/gr_0123/revoke", "/api/assistant/gr_0123456789ABCDEF01234567", "/api/assistant/../actors/revoke", "/api/assistant/GRANT/tunnel/delete"] {
        assert_eq!(go(&ctx, "POST", &at(p), &[("x-xenonet-window", &key)], Some(json!({}))).await.status, 404, "{p}");
    }
    assert_eq!(code(&go(&ctx, "GET", "/api/assistant/audit?grant=everyone", &[], None).await), (400, json!("bad-request"), json!("grant is a grant's id")));
    // With remote actors off, there's nothing to reach.
    let mut c = Cores::pending(true, false);
    xenonet_service::serve::wire_root(&mut c);
    c.verify = f.clone();
    let off = Ctx::for_tests(c);
    assert_eq!(code(&go(&off, "GET", "/api/assistant", &[], None).await).1, json!("off"));
}

#[tokio::test]
async fn with_actors_off_a_token_reaches_nothing() {
    let mut c = Cores::pending(false, false);
    xenonet_service::serve::wire_root(&mut c);
    c.engine = Arc::new(Fake::new());
    let off = Ctx::for_tests(c);
    let r = go(&off, "POST", "/api/engine/whoami", &[("authorization", &token('a'))], Some(json!({}))).await;
    assert_eq!((r.status, r.body_json()["code"].clone()), (503, json!("off")));
}

// ---------- test/delivery-routes.test.js ----------

#[tokio::test]
async fn deliverys_controls_are_yours_never_an_actors_or_an_agents() {
    let (ctx, f) = service();
    assert_eq!(go(&ctx, "POST", "/api/delivery/pause", &[], Some(json!({ "paused": true }))).await.body_json()["paused"], json!(true));
    go(&ctx, "POST", "/api/delivery/grant", &[], Some(json!({ "actor": "actor:wren", "scope": "project:atlas", "hours": 2 }))).await;
    assert_eq!(f.was("grant")[0], json!(["actor:wren", "project:atlas", 7200000.0]));
    let r = go(&ctx, "POST", "/api/delivery/allow", &[], Some(json!({ "session": ME, "hours": 1 }))).await;
    assert_eq!(r.body_json(), json!({ "session": ME, "until": 1 }));
    assert_eq!(go(&ctx, "POST", "/api/delivery/allow", &[], Some(json!({ "session": "fix the bug" }))).await.status, 400, "not a session's id");
    assert_eq!(go(&ctx, "POST", "/api/delivery/allow", &[], Some(json!({ "session": "ses_abc123" }))).await.body_json()["session"], json!("opencode:ses-abc123"));
    assert_eq!(go(&ctx, "POST", "/api/delivery/grant", &[], Some(json!({ "actor": "actor:wren", "scope": "fix the bug" }))).await.status, 400);
    assert_eq!(go(&ctx, "POST", "/api/delivery/pause", &[("authorization", "Bearer x")], None).await.status, 403, "never an actor");
    *f.person.lock().unwrap() = json!({ "ok": false, "reason": "this is yours to do" });
    assert_eq!(go(&ctx, "POST", "/api/delivery/pause", &[], Some(json!({ "paused": false }))).await.status, 403, "never an agent");
    assert_eq!(f.was("setPaused"), vec![json!(true)]);
    // Reading them is a read that matters: not with the file alone, from
    // under an agent; a session XenoNet checked reads them.
    assert_eq!(go(&ctx, "GET", "/api/delivery?audit=7", &[], None).await.body_json()["code"], json!("checked"));
    let state = go(&ctx, "GET", "/api/delivery?audit=7", &[AGENT], None).await.body_json();
    assert_eq!((state["paused"].clone(), state["audit"].clone()), (json!(true), json!({ "n": 7 })));
}

#[tokio::test]
async fn the_channel_operation_answers_a_claude_code_session_and_no_one_else() {
    let (ctx, f) = service();
    let r = go(&ctx, "POST", "/api/engine/channel", &[AGENT], Some(json!({ "waitSeconds": 5 }))).await;
    assert_eq!(r.body_json(), json!({ "items": [{ "id": 1, "text": "hi" }] }));
    assert_eq!(f.was("poll")[0], json!([ME, 5000]));
    let codex = go(&ctx, "POST", "/api/engine/channel", &[("x-xenonet-agent", "codex:bbbbbbbb-0002")], None).await;
    assert_eq!(codex.body_json(), json!({ "items": [], "off": true }));
    assert_eq!(go(&ctx, "POST", "/api/engine/channel", &[("authorization", "Bearer x")], None).await.status, 404);
    go(&ctx, "POST", "/api/engine/peers", &[AGENT], Some(json!({ "scope": "app:opencode status:idle" }))).await;
    go(&ctx, "POST", "/api/engine/peers", &[AGENT], Some(json!({ "scope": "nonsense here" }))).await;
    let scopes: Vec<Value> = f.was("peers").iter().map(|c| c[1]["scope"].clone()).collect();
    assert_eq!(scopes, vec![json!("app:opencode status:idle"), json!("repo")]);
}

// ---------- test/workspace-routes.test.js ----------

#[tokio::test]
async fn changing_the_projects_folder_is_yours() {
    let (ctx, f) = service();
    *f.person.lock().unwrap() = json!({ "ok": false, "reason": "this is yours to do, and it came from under a Claude Code process; run it in your own terminal or in XenoNet" });
    for (method, body) in [("POST", Some(json!({ "path": "~/Clients" }))), ("DELETE", None)] {
        let r = go(&ctx, method, "/api/workspace/root", &[], body).await;
        assert_eq!(
            (r.status, r.body_json()),
            (403, json!({ "error": "this is yours to do, and it came from under a Claude Code process; run it in your own terminal or in XenoNet", "code": "yours" })),
            "{method}"
        );
    }
    assert!(f.was("setRoot").is_empty(), "no folder changed");
    // Looking and checking are anyone's.
    assert_eq!(go(&ctx, "GET", "/api/workspace/root", &[], None).await.status, 200);
    assert_eq!(go(&ctx, "POST", "/api/workspace/check", &[], Some(json!({ "path": "~/Clients" }))).await.body_json(), json!({ "ok": true, "path": "~/Clients" }));
    assert_eq!(f.was("person").len(), 2);
}

#[tokio::test]
async fn from_your_terminal_the_folder_changes_and_goes_back() {
    let (ctx, f) = service();
    assert_eq!(go(&ctx, "POST", "/api/workspace/root", &[], Some(json!({ "path": "~/Clients" }))).await.body_json(), json!({ "path": "~/Clients", "changed": true }));
    assert_eq!(go(&ctx, "DELETE", "/api/workspace/root", &[], None).await.status, 200);
    assert_eq!(go(&ctx, "POST", "/api/workspace/root", &[], Some(json!({}))).await.status, 400, "no folder named");
    assert_eq!(f.was("setRoot"), vec![json!("~/Clients"), Value::Null]);
}

#[tokio::test]
async fn disconnecting_names_apps_or_with_no_body_every_one() {
    let (ctx, f) = service();
    for body in [None, Some(json!({})), Some(json!({ "apps": ["codex"] }))] {
        assert_eq!(go(&ctx, "DELETE", "/api/engine/connect", &[], body).await.body_json(), json!({ "removed": true }));
    }
    assert_eq!(f.was("remove"), vec![Value::Null, Value::Null, json!(["codex"])]);
}

#[tokio::test]
async fn a_folder_taken_away_loses_xenonet_and_the_answer_says_so() {
    let (ctx, f) = service();
    *f.named_roots.lock().unwrap() = vec!["/h/.claude-work".into(), "/h/.claude-play".into()];
    let put = |roots: Value| Some(json!({ "app": "claude", "roots": roots }));
    // Keeping one and adding none takes the other away, and only that.
    let r = go(&ctx, "PUT", "/api/workspace/app-roots", &[], put(json!(["/h/.claude-work"]))).await;
    assert_eq!(r.status, 200, "{:?}", r.body_json());
    assert_eq!(f.was("removeRoot"), vec![json!(["claude", "/h/.claude-play"])]);
    assert_eq!(r.body_json()["hooks"], json!([{ "app": "claude", "root": "/h/.claude-play", "hooks": "removed" }]));
    // Naming one more takes none away: no hooks removed, none said.
    let r = go(&ctx, "PUT", "/api/workspace/app-roots", &[], put(json!(["/h/.claude-work", "/h/.claude-new"]))).await;
    assert_eq!(f.was("removeRoot").len(), 1);
    assert!(r.body_json().get("hooks").is_none());
    // Naming none takes the rest away.
    let r = go(&ctx, "PUT", "/api/workspace/app-roots", &[], put(json!([]))).await;
    assert_eq!(f.was("removeRoot").len(), 3);
    assert_eq!(r.body_json()["hooks"].as_array().map(Vec::len), Some(2));
}

#[tokio::test]
async fn a_folder_taken_away_loses_xenonet_though_the_caller_hung_up() {
    let (ctx, f) = service();
    *f.named_roots.lock().unwrap() = vec!["/h/.claude-work".into()];
    let mut asked = Box::pin(go(&ctx, "PUT", "/api/workspace/app-roots", &[], Some(json!({ "app": "claude", "roots": [] }))));
    // Asked once, then dropped as hyper drops a request whose caller is gone.
    std::future::poll_fn(|cx| {
        assert!(std::future::Future::poll(asked.as_mut(), cx).is_pending());
        std::task::Poll::Ready(())
    })
    .await;
    drop(asked);
    for _ in 0..100 {
        tokio::task::yield_now().await;
    }
    assert_eq!(f.was("removeRoot"), vec![json!(["claude", "/h/.claude-work"])]);
}

// ---------- reads of another machine ----------

#[tokio::test]
async fn another_machines_reads_are_the_windows_and_go_over_svc2() {
    let (ctx, _) = service();
    // Another machine's session, by its agent's agt_, which this machine
    // doesn't have.
    let id = "agt_abcdefghijklmnopqrstuvwxyz234567".to_string();
    // Only XenoNet's own window reads another machine's: never an agent
    // here, an actor, or a page without the window's key.
    let key = ctx.window_key.reveal().to_string();
    let w = [("x-xenonet-window", key.as_str())];
    let actor = [("x-xenonet-window", key.as_str()), ("authorization", "Bearer xnt_x")];
    for (who, headers) in [("an agent", &[AGENT][..]), ("an actor", &actor[..]), ("a page without the key", &[][..])] {
        for path in [
            format!("/api/session/{}/transcript", urlencode(&id)),
            format!("/api/session/{}/stats", urlencode(&id)),
            format!("/api/collision?a={}&b={}", urlencode("@vm1:claude:1"), urlencode("@vm1:claude:2")),
            "/api/mcp?server=agent-wiki&host=vm1".to_string(),
        ] {
            let r = go(&ctx, "GET", &path, headers, None).await;
            assert_eq!((r.status, r.body_json()["code"].clone()), (403, json!("window")), "{who}: {path}");
        }
    }
    // From the window, an agent on no machine this one knows of: none.
    let r = go(&ctx, "GET", &format!("/api/session/{}/transcript", urlencode(&id)), &w, None).await;
    assert_eq!(r.status, 404, "{}", r.body_json());
    assert_eq!(go(&ctx, "GET", &format!("/api/session/{}/stats", urlencode(&id)), &w, None).await.status, 404);
    // Another machine's MCP servers stay on it.
    assert_eq!(go(&ctx, "GET", "/api/mcp?server=agent-wiki&host=vm1", &w, None).await.status, 404);
    assert_eq!(go(&ctx, "GET", "/api/hosts", &[], None).await.status, 404, "hosts over SSH are gone");
}

fn urlencode(s: &str) -> String {
    s.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-_.!~*'()".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
}

// ---------- test/environments.test.js ----------

#[tokio::test]
async fn environment_settings_persist_and_bad_or_unauthorized_choices_are_refused() {
    let (ctx, f) = service();
    let mut events = ctx.events.subscribe();
    events.recv().await;
    let r = go(&ctx, "GET", "/api/environment", &[], None).await.body_json();
    assert_eq!(r["current"], json!("trench"));
    let ids: Vec<Value> = r["environments"].as_array().unwrap().iter().map(|e| e["id"].clone()).collect();
    assert_eq!(ids, vec![json!("nebula"), json!("aurora"), json!("trench"), json!("vault")]);
    go(&ctx, "POST", "/api/environment", &[], Some(json!({ "id": "vault" }))).await;
    assert_eq!(*f.environment.lock().unwrap(), json!("vault"));
    assert_eq!(events.recv().await.unwrap(), bytes::Bytes::from("event: environment\ndata: {\"id\":\"vault\"}\n\n"));
    assert_eq!(go(&ctx, "POST", "/api/environment", &[], Some(json!({ "id": "unknown" }))).await.status, 404);
    *f.person.lock().unwrap() = json!({ "ok": false, "reason": "no" });
    go(&ctx, "POST", "/api/environment", &[], Some(json!({ "id": "aurora" }))).await;
    assert_eq!(*f.environment.lock().unwrap(), json!("vault"));
    // A method the route doesn't take has no row (routes/rules.rs).
    assert_eq!(go(&ctx, "PUT", "/api/environment", &[], None).await.status, 404);
}

// ---------- test/integrations-routes.test.js ----------

#[tokio::test]
async fn integration_reads_are_yours_and_bearer_actors_cant_read_or_write() {
    let (ctx, f) = service();
    for route in ["/api/integrations", "/api/integrations/history", "/api/integrations/pi", "/api/integrations/sandbox/review?id=job"] {
        assert_eq!(go(&ctx, "GET", route, &[("authorization", "Bearer actor")], None).await.status, 403);
    }
    *f.person.lock().unwrap() = json!({ "ok": false, "reason": "no" });
    for route in ["/api/integrations", "/api/integrations/history"] {
        assert_eq!(go(&ctx, "GET", route, &[], None).await.status, 403);
    }
    assert!(f.calls.lock().unwrap().iter().all(|(n, _)| n == "person"));
}

#[tokio::test]
async fn every_integration_change_needs_the_window_before_its_body_is_read() {
    let (ctx, f) = service();
    for suffix in ["route/preview", "route/send", "route/outcome", "sandbox/check", "sandbox/launch", "sandbox/delete", "pi/import"] {
        let r = go(&ctx, "POST", &format!("/api/integrations/{suffix}"), &[], Some(json!({}))).await;
        assert_eq!(r.status, 403, "no window key: {suffix}");
    }
    assert!(f.calls.lock().unwrap().iter().all(|(n, _)| n == "person"));
}

#[tokio::test]
async fn the_integration_routes_pass_what_each_method_takes() {
    let (ctx, f) = service();
    let key = ctx.window_key.reveal().to_string();
    let w = [("x-xenonet-window", key.as_str())];
    for (suffix, name, body, args) in [
        ("route/preview", "routing.preview", json!({ "request": "task" }), json!([{ "request": "task" }])),
        ("route/send", "routing.route", json!({ "ticket": "t" }), json!(["t"])),
        ("route/outcome", "routing.outcome", json!({ "id": "d", "outcome": "useful" }), json!(["d", "useful"])),
        ("sandbox/export", "shell.exportReview", json!({ "id": "job", "revision": "r" }), json!(["job", "r"])),
        ("pi/enable", "enablePi", json!({ "on": true }), json!([true])),
    ] {
        assert_eq!(go(&ctx, "GET", &format!("/api/integrations/{suffix}"), &w, None).await.status, 404, "never on GET");
        let r = go(&ctx, "POST", &format!("/api/integrations/{suffix}"), &w, Some(body)).await;
        assert_eq!(r.body_json()["name"], json!(name));
        assert_eq!(f.was(name)[0], args);
    }
    go(&ctx, "GET", "/api/integrations/history?q=test&kind=decision", &[], None).await;
    assert_eq!(f.was("history")[0], json!([{ "q": "test", "kind": "decision" }]));
    go(&ctx, "GET", "/api/integrations/sandbox/review?id=job", &[], None).await;
    assert_eq!(f.was("shell.review")[0], json!(["job"]));
    *f.fail_integration.lock().unwrap() = Some(CoreError::of(Kind::Integration, 409, "expired", "Preview again."));
    let r = go(&ctx, "POST", "/api/integrations/route/send", &w, Some(json!({}))).await;
    assert_eq!((r.status, r.body_json()), (409, json!({ "error": "Preview again.", "code": "expired" })));
    *f.fail_integration.lock().unwrap() = Some(CoreError::new("PRIVATE_TOKEN"));
    let r = go(&ctx, "POST", "/api/integrations/pi/import", &w, Some(json!({}))).await;
    assert_eq!(r.status, 502);
    assert!(!r.body_json().to_string().contains("PRIVATE_TOKEN"));
    let r = go(&ctx, "POST", "/api/integrations/pi/import", &w, None).await;
    assert_eq!(r.status, 502, "an empty body is {{}}, which reaches the integration");
}

// ---------- server/index.js's own checks ----------

#[tokio::test]
async fn the_version_header_and_pending_cores() {
    let (ctx, _) = service();
    let r = go(&ctx, "GET", "/api/health", &[("x-xenonet-api-version", "2")], None).await;
    assert_eq!((r.status, r.body_json()["api"].clone()), (426, json!({ "min": 1, "max": 1 })));
    assert_eq!(go(&ctx, "GET", "/api/health", &[("x-xenonet-api-version", "1")], None).await.status, 200);
    let r = go(&ctx, "GET", "/api/digest", &[], None).await;
    assert_eq!((r.status, r.body_json()["code"].clone()), (501, json!("pending")), "a core not in Rust yet says so");
    assert_eq!(go(&ctx, "GET", "/api/nothing-here", &[], None).await.status, 404);
    let r = go(&ctx, "POST", "/api/layout", &[], None).await;
    assert_eq!(r.status, 501);
}

#[tokio::test]
async fn bodies_that_arent_json_or_are_too_big_are_the_clients_error() {
    let (ctx, _) = service();
    let r = api(&ctx, local(&ctx, Req::fake("POST", "/api/layout", &[], Some("{ not json")))).await;
    assert_eq!(r.err().and_then(|e| e.status), Some(400));
    let big = format!("{{\"positions\":{{}},\"pad\":\"{}\"}}", "x".repeat(1 << 20));
    let r = api(&ctx, local(&ctx, Req::fake("POST", "/api/layout", &[], Some(&big)))).await;
    assert_eq!(r.err().and_then(|e| e.status), Some(413));
}

#[tokio::test]
async fn the_windows_message_needs_its_key_and_a_session_or_an_actor() {
    let (ctx, f) = service();
    let r = go(&ctx, "POST", "/api/actors/you/message", &[], Some(json!({ "to": "actor:muse", "text": "hi" }))).await;
    assert_eq!((r.status, r.body_json()["code"].clone()), (403, json!("yours")));
    let key = ctx.window_key.reveal().to_string();
    let r = go(&ctx, "POST", "/api/actors/you/message", &[("x-xenonet-window", &key), ("authorization", "Bearer x")], Some(json!({ "to": "actor:muse" }))).await;
    assert_eq!(r.status, 403, "never with a token");
    for to in ["repo", "all", "@nohost", "actor:you", "@laptop:nothing"] {
        let r = go(&ctx, "POST", "/api/actors/you/message", &[("x-xenonet-window", &key)], Some(json!({ "to": to, "text": "hi" }))).await;
        assert_eq!((r.status, r.body_json()["code"].clone()), (400, json!("bad-request")), "one session or actor, by its id: {to}");
    }
    let r = go(&ctx, "POST", "/api/actors/you/message", &[("x-xenonet-window", &key)], Some(json!({ "to": "actor:muse", "text": "hi" }))).await;
    assert_eq!(r.status, 200);
    assert_eq!(f.was("send")[0][0], json!("actor:you"));
    assert_eq!(f.was("send")[0][2], json!({ "method": "window", "process": "n/a", "attestation": "n/a" }));
    // A session here, or one on another machine of the network, as you.
    for to in [ME.to_string(), "agt_abcdefghijklmnopqrstuvwxyz234567".to_string()] {
        let r = go(&ctx, "POST", "/api/actors/you/message", &[("x-xenonet-window", &key)], Some(json!({ "to": to, "text": "hi" }))).await;
        assert_eq!(r.status, 200, "{to}");
    }
    assert_eq!(f.was("send").len(), 3);
}

#[tokio::test]
async fn the_plugins_copy_of_a_hook_stands_by_while_connects_own_is_there() {
    let (ctx, f) = service();
    *f.connected.lock().unwrap() = vec!["Stop".into()];
    let event = |name: &str| Some(json!({ "session_id": "11111111-2222-3333-4444-555555555555", "hook_event_name": name }));
    assert_eq!(go(&ctx, "POST", "/api/hook/claude?via=plugin", &[], event("Stop")).await.status, 204);
    assert_eq!((f.was("check").len(), f.was("hook").len()), (0, 0), "neither checked nor heard");
    assert_eq!(f.was("hookConnected"), vec![json!("Stop")]);
    // connect's own copy counts, and isn't asked about.
    go(&ctx, "POST", "/api/hook/claude", &[], event("Stop")).await;
    assert_eq!((f.was("hook").len(), f.was("hookConnected").len()), (1, 1));
    // An event connect has no hook for: the plugin's copy is heard.
    go(&ctx, "POST", "/api/hook/claude?via=plugin", &[], event("UserPromptSubmit")).await;
    assert_eq!(f.was("hook"), vec![json!(["claude", "Stop"]), json!(["claude", "UserPromptSubmit"])]);
    assert_eq!(f.was("noteHook"), vec![json!([ME, "Stop"]), json!([ME, "UserPromptSubmit"])], "each event noted once");
}

#[tokio::test]
async fn claude_codes_hooks_pass_over_what_cursor_and_grok_send_them() {
    let (ctx, f) = service();
    let sid = "11111111-2222-3333-4444-555555555555";
    for body in [
        json!({ "session_id": sid, "hook_event_name": "SessionStart", "cursor_version": "3.19.7" }),
        json!({ "session_id": sid, "hookEventName": "stop", "hook_event_name": "Stop", "reason": "end_turn" }),
        json!({ "sessionId": sid, "hook_event_name": "Stop" }),
    ] {
        for route in ["/api/hook/claude", "/api/hook/claude/listen"] {
            assert_eq!(go(&ctx, "POST", route, &[], Some(body.clone())).await.status, 204, "{route} {body}");
        }
    }
    assert_eq!((f.was("check").len(), f.was("noteHook").len(), f.was("hook").len()), (0, 0, 0), "neither checked, noted nor heard");
}

#[tokio::test]
async fn claude_codes_hooks_are_checked_against_the_sessions_process() {
    let (ctx, f) = service();
    assert_eq!(go(&ctx, "POST", "/api/hook/claude", &[], Some(json!({ "session_id": "not-a-session" }))).await.status, 204);
    assert_eq!(f.was("check"), Vec::<Value>::new());
    *f.check.lock().unwrap() = json!({ "ok": false, "reason": "that's another process's session" });
    let r = go(&ctx, "POST", "/api/hook/claude", &[], Some(json!({ "session_id": "11111111-2222-3333-4444-555555555555", "hook_event_name": "Stop" }))).await;
    assert_eq!(status_error(&r), (403, json!("that's another process's session")));
    assert_eq!(f.was("check")[0], json!([ME, true]));
}

// ---------- the tray app's routes (routes/tray.rs) ----------

/// A service for the tray: the map's summary and the process checks.
fn tray_service() -> (Arc<Ctx>, Arc<Fake>) {
    let f = Arc::new(Fake::new());
    let mut c = Cores::pending(false, false);
    xenonet_service::serve::wire_root(&mut c);
    c.verify = f.clone();
    c.state = f.clone();
    (Ctx::for_tests(c), f)
}

#[tokio::test]
async fn the_trays_routes_need_its_key_and_you_never_an_agent_or_an_actor() {
    let (ctx, f) = tray_service();
    let key = ctx.tray_key.reveal().to_string();
    let tray = ("x-xenonet-tray", key.as_str());
    let wrong = "0".repeat(64);
    let code = |r: &Reply| (r.status, r.body_json()["code"].clone());
    // No key, a wrong one, the window's, or an actor's token beside it:
    // refused before the process is looked at, on any path, so none can be
    // probed.
    for headers in [vec![], vec![("x-xenonet-tray", wrong.as_str())], vec![tray, ("authorization", "Bearer x")], vec![("x-xenonet-window", ctx.window_key.reveal())]] {
        for (method, path) in [("GET", "/api/tray/v1/status"), ("GET", "/api/tray/v1/events"), ("POST", "/api/tray/v1/open-console"), ("GET", "/api/tray/v1/nope")] {
            let r = go(&ctx, method, path, &headers, None).await;
            assert_eq!(code(&r), (403, json!("tray")), "{method} {path} {headers:?}");
        }
    }
    assert_eq!(f.was("person"), Vec::<Value>::new());
    // With the key, the request must still be yours.
    *f.person.lock().unwrap() = json!({ "ok": false, "reason": "this is yours to do, and it came from under a Claude Code process" });
    let r = go(&ctx, "GET", "/api/tray/v1/status", &[tray], None).await;
    assert_eq!(
        (r.status, r.body_json()["code"].clone(), r.body_json()["error"].clone()),
        (403, json!("yours"), json!("this is yours to do, and it came from under a Claude Code process"))
    );
    *f.person.lock().unwrap() = json!({ "ok": true });
    // The status: what waits in the console's words, checked against its schema.
    let r = go(&ctx, "GET", "/api/tray/v1/status", &[tray], None).await;
    assert_eq!(r.status, 200);
    let s = r.body_json();
    assert_eq!((s["schema"].clone(), s["running"].clone(), s["working"].clone(), s["needsYou"]["count"].clone()), (json!("tray/status/v1"), json!(true), json!(2), json!(1)));
    assert_eq!((s["needsYou"]["items"][0]["title"].clone(), s["needsYou"]["items"][0]["words"].clone()), (json!("Rate-limit the API"), json!("asks")));
    assert_eq!((s["gateway"]["state"].clone(), s["network"]["link"].clone(), s["desktop"].clone()), (json!("off"), json!("off"), json!(false)));
    assert!(xenonet_schema::typed::fits::<xenonet_model::tray::Status>(&s), "{s}");
    // The events: a stream.
    let r = go(&ctx, "GET", "/api/tray/v1/events", &[tray], None).await;
    assert_eq!((r.status, r.header("content-type")), (200, Some("text/event-stream")));
    // Opening the console: with no Desktop connected, the tray opens it itself.
    let r = go(&ctx, "POST", "/api/tray/v1/open-console", &[tray], Some(json!({ "id": S }))).await;
    assert_eq!(r.body_json(), json!({ "ok": true, "opened": null, "url": format!("http://127.0.0.1:{}/", ctx.config.port) }));
    assert_eq!(go(&ctx, "POST", "/api/tray/v1/open-console", &[tray], None).await.status, 200, "no id: the console as it is");
    assert_eq!(go(&ctx, "POST", "/api/tray/v1/open-console", &[tray], Some(json!({ "id": "https://example.com" }))).await.status, 400);
    assert_eq!(go(&ctx, "GET", "/api/tray/v1/nope", &[tray], None).await.status, 404);
}

// ---------- the credential and the rules table (routes/rules.rs) ----------

#[tokio::test]
async fn every_route_takes_a_credential_and_one_with_no_row_is_refused() {
    let (ctx, f) = service();
    let bare = |method: &str, path: &str| {
        let ctx = ctx.clone();
        let (method, path) = (method.to_string(), path.to_string());
        async move { answered(&ctx, &method, &path, api(&ctx, Req::fake(&method, &path, &[], None)).await) }
    };
    // Without one: 401, in XenoNet's error shape, before anything is read.
    for (m, p) in
        [("GET", "/api/graph"), ("GET", "/api/engine/state"), ("POST", "/api/engine/send"), ("GET", "/api/delivery"), ("POST", "/api/theme"), ("GET", "/api/svc/desk/notes")]
    {
        let r = bare(m, p).await;
        assert_eq!((r.status, r.body_json()["code"].clone()), (401, json!("credential")), "{m} {p}");
        assert!(r.body_json()["error"].as_str().unwrap().contains("api-<port>.cred"));
    }
    assert!(f.was("snapshot").is_empty(), "no core was asked");
    // A credential that isn't this service's is none.
    let r = api(&ctx, Req::fake("GET", "/api/graph", &[("x-xenonet-credential", &"0".repeat(64))], None)).await.unwrap();
    assert_eq!(r.status, 401);
    // The open routes need none.
    assert_eq!(bare("GET", "/api/health").await.status, 200);
    // A path with no row, or a method its row doesn't take, is refused
    // before any handler runs, with the credential or without.
    for (m, p) in [("GET", "/api/brand-new"), ("PUT", "/api/graph"), ("POST", "/api/engine/state"), ("GET", "/api/projects/rules")] {
        let r = go(&ctx, m, p, &[], None).await;
        assert_eq!(r.body_json(), json!({ "error": "not found" }), "{m} {p}");
        assert_eq!(r.status, 404);
    }
    assert_eq!(go(&ctx, "PATCH", "/api/actors/wren", &[], None).await.body_json()["code"], json!("not-found"));
    // The window's cookie is the window's credential, as its key is.
    let cookie = format!("theme=1; xenonet-window-{}={}", ctx.config.port, ctx.window_key.reveal());
    let r = api(&ctx, Req::fake("GET", "/api/engine/state", &[("cookie", &cookie)], None)).await.unwrap();
    assert_eq!(r.status, 200, "{}", r.body_json());
    let other_port = format!("xenonet-window-1={}", ctx.window_key.reveal());
    assert_eq!(api(&ctx, Req::fake("GET", "/api/graph", &[("cookie", &other_port)], None)).await.unwrap().status, 401, "another port's cookie");
}

#[tokio::test]
async fn reads_that_matter_take_the_window_a_checked_session_or_you() {
    let (ctx, f) = service();
    let key = ctx.window_key.reveal().to_string();
    *f.person.lock().unwrap() = json!({ "ok": false, "reason": "this is yours to do, and it came from under a Claude Code process; run it in your own terminal or in XenoNet" });
    for p in ["/api/engine/state", "/api/delivery", "/api/search?q=refunds", "/api/handoff?nodeId=x", "/api/collision?a=claude:x&b=claude:y"] {
        // The file's credential alone, from under an agent: refused, as an
        // unchecked caller authz doesn't let read it.
        let r = go(&ctx, "GET", p, &[], None).await;
        assert_eq!((r.status, r.body_json()["code"].clone()), (403, json!("checked")), "{p}");
        assert!(r.body_json()["error"].as_str().unwrap().contains("unchecked agent"), "{p}");
        // The window, or a session whose process passes the check.
        assert_ne!(go(&ctx, "GET", p, &[("x-xenonet-window", &key)], None).await.status, 403, "{p}: the window");
        assert_ne!(go(&ctx, "GET", p, &[AGENT], None).await.status, 403, "{p}: a checked session");
        // Never an actor's token: actors read through their grants.
        assert_eq!(go(&ctx, "GET", p, &[("authorization", "Bearer x")], None).await.body_json()["code"], json!("yours"), "{p}: an actor");
    }
    // A session whose process doesn't pass is refused for what it is.
    *f.check.lock().unwrap() = json!({ "ok": false, "reason": "requests in claude:x's name have to come from a Claude Code process" });
    let r = go(&ctx, "GET", "/api/engine/state", &[AGENT], None).await;
    assert_eq!(r.status, 403);
    // From your own terminal it reads.
    *f.person.lock().unwrap() = json!({ "ok": true });
    assert_eq!(go(&ctx, "GET", "/api/engine/state", &[], None).await.status, 200);
    // The map is any local surface's.
    *f.person.lock().unwrap() = json!({ "ok": false, "reason": "no" });
    assert_ne!(go(&ctx, "GET", "/api/graph", &[], None).await.status, 403);
}
