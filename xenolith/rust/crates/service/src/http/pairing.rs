//! Browser sign-in. A code is single-use, held in memory and replaced on
//! reissue. Sessions expire independently and never work as MCP grants.
use super::{Reply, Request, owner};
use serde_json::{Value, json};
use std::sync::Mutex;
use std::time::{Duration, Instant};

#[derive(Default)]
pub(super) struct Pairs {
    client: Mutex<Option<ClientCode>>,
    code: Mutex<Option<(String, Instant)>>,
    browsers: Mutex<owner::browsers::Browsers>,
}

struct ClientCode {
    code: String,
    until: Instant,
    append: bool,
    broker: bool,
    project: Option<String>,
}
pub(super) fn hours(config: &Value) -> u64 {
    config["browserSessionHours"].as_u64().filter(|n| (1..=720).contains(n)).unwrap_or(12)
}

const COOKIE: &str = "__Host-xenolith";
fn cookie(value: &str, seconds: u64) -> String {
    format!("{COOKIE}={value}; Path=/; Secure; HttpOnly; SameSite=Strict; Max-Age={seconds}")
}

// A cookie is ambient authority. Require the window's non-simple header even
// for reads. Only use it on the direct HTTPS listener, never for MCP.
pub(super) fn credential(req: &Request) -> Option<String> {
    if let Some(key) = req.header("x-xenolith-session") {
        return Some(key);
    }
    if req.https.is_none() || !req.url.starts_with("/api/") || req.header("x-xenolith").as_deref() != Some("ui") {
        return None;
    }
    let cookies = req.header("cookie")?;
    let mut keys = cookies.split(';').filter_map(|c| c.trim().split_once('=')).filter(|(name, _)| *name == COOKIE);
    let (_, key) = keys.next()?;
    keys.next().is_none().then(|| key.to_owned())
}

#[test]
fn browser_limits() {
    for bad in [json!(0), json!(-1), json!(721), json!("336"), Value::Null] {
        assert_eq!(hours(&json!({"browserSessionHours":bad})), 12);
    }
    for n in [1, 336, 720] {
        assert_eq!(hours(&json!({"browserSessionHours":n})), n);
    }
}

impl Pairs {
    pub(super) fn new(browsers: owner::browsers::Browsers) -> Self {
        Self { browsers: Mutex::new(browsers), ..Self::default() }
    }
    pub(super) fn persistent(&self) -> bool {
        self.browsers.lock().unwrap().persistent()
    }
    pub(super) fn disconnect_all(&self, req: &Request) -> Reply {
        let mut pending = self.code.lock().unwrap();
        let mut browsers = self.browsers.lock().unwrap();
        if !browsers.persistent() || browsers.revoke_all().is_err() {
            return revoke_error();
        }
        *pending = None;
        let reply = Reply::json(200, &json!({"ok":true}));
        if req.https.is_some() { reply.with("Set-Cookie", &cookie("", 0)) } else { reply }
    }

    pub(super) fn client_code(&self, app: &super::App, req: &Request) -> Reply {
        let body = req.body().ok().and_then(|b| serde_json::from_slice::<Value>(b).ok()).unwrap_or_default();
        let mut project = None;
        let append = match body["access"].as_str() {
            Some("worker") => {
                use xenolith_core::spaces::{SpaceId, exists};
                let state = app.state();
                let Some(id) = body["project"].as_str().and_then(|s| SpaceId::parse(s).ok()).filter(|id| id.kind == "project" && state.wiki_dir.as_ref().is_some_and(|root| exists(root, id))) else {
                    return Reply::json(400, &json!({"error":"Select an existing project."}));
                };
                project = Some(id.to_string());
                false
            }
            Some("read") => false,
            Some("append" | "projects") => true,
            _ => return Reply::json(400, &json!({"error":"Choose read or append."})),
        };
        let Ok(random) = owner::secret() else { return unavailable() };
        let code = format!("xl_app_{}", &random[..32]);
        *self.client.lock().unwrap() = Some(ClientCode { code: code.clone(), until: Instant::now() + Duration::from_secs(300), append, broker: body["access"] == "projects", project });
        Reply::json(200, &json!({"code":code}))
    }

    pub(super) fn redeem(&self, app: &super::App, shown: &str, req: &Request) -> Reply {
        use xenolith_core::{access, audit, paths::AppPaths, text::now_ms};
        let fail = || Reply::json(401, &json!({"error":"Invalid or expired app code."}));
        let Ok(msg) = serde_json::from_slice::<Value>(req.body().unwrap_or_default()) else { return fail() };
        if msg["method"] != "xenolith/connect" || msg["id"] != 1 || msg["jsonrpc"] != "2.0" {
            return fail();
        }
        let mut slot = self.client.lock().unwrap();
        let Some(ClientCode { code, until, append, broker, project }) = slot.as_ref() else { return fail() };
        if *until <= Instant::now() || !owner::matches(code, shown) {
            return fail();
        }
        let worker = project.is_some();
        let broker = *broker;
        let target = project.as_deref().unwrap_or("machine:local").to_string();
        let level = if *append { "append" } else { "read" };
        *slot = None;
        drop(slot);
        let Some(scope) = access::parse_scope(&format!("ctx:{level}:{target}")) else { return unavailable() };
        let Ok(id) = owner::secret() else { return unavailable() };
        let subject = format!(
            "client:{}-{}",
            if broker {
                "broker"
            } else if worker {
                "worker"
            } else {
                "device"
            },
            &id[..16]
        );
        let now = now_ms();
        let Ok((token, revocation, expires)) = app.mint(&subject, std::slice::from_ref(&scope), now + if worker { 86400000 } else { 30 * 86400000 }) else { return unavailable() };
        let paths = AppPaths::current();
        let Ok(rec) = access::update(&paths, |p| {
            p.grant(&subject, scope.clone(), expires - now, "owner", now)?;
            p.record(
                &subject,
                vec![scope],
                if broker {
                    "Project broker"
                } else if worker {
                    "Project worker"
                } else {
                    "Paired app"
                },
                &revocation,
                expires,
                now,
            )
        }) else {
            return unavailable();
        };
        audit::best_effort(&paths, "token", "owner", vec![("subject", json!(subject)), ("level", json!(level)), ("revocation", json!(revocation))]);
        Reply::json(200, &json!({"jsonrpc":"2.0","id":1,"result":{"token":token,"id":rec.id,"projects":broker,"worker":worker,"expiresAt":expires}}))
    }
    pub(super) fn issue(&self, app: &super::App) -> Reply {
        let Ok(mut code) = owner::secret() else { return unavailable() };
        code.truncate(32);
        *self.code.lock().unwrap() = Some((code.clone(), Instant::now() + Duration::from_secs(300)));
        Reply::json(200, &json!({"code":code,"url":format!("{}/ui/",app.https_url.clone().unwrap_or_else(||format!("http://127.0.0.1:{}",app.port)))}))
    }
    pub(super) fn disconnect(&self, req: &Request, key: &str) -> Reply {
        if self.browsers.lock().unwrap().revoke(key).is_err() {
            return revoke_error();
        }
        let reply = Reply::json(200, &json!({"ok":true}));
        if req.https.is_some() && req.header("x-xenolith-session").is_none() {
            return reply.with("Set-Cookie", &cookie("", 0));
        }
        reply
    }
    pub(super) fn expiry(&self, req: &Request) -> Option<i64> {
        credential(req).and_then(|key| self.browsers.lock().unwrap().expiry(&key, req.header("x-xenolith-session").is_none()))
    }
    pub(super) fn exchange(&self, req: &Request, hours: u64) -> Reply {
        let body = req.body().ok().filter(|b| b.len() < 512).and_then(|b| serde_json::from_slice::<Value>(b).ok()).unwrap_or_default();
        let shown = body["code"].as_str().unwrap_or("");
        let mut slot = self.code.lock().unwrap();
        if !slot.as_ref().is_some_and(|(code, until)| *until > Instant::now() && owner::matches(code, shown)) {
            return Reply::json(401, &json!({"error":"Invalid or expired code. Request a new code."}));
        }
        let Ok(session) = owner::secret() else { return unavailable() };
        let seconds = hours * 3600;
        let remember = req.https.is_some() && body["remember"] == true;
        if self.browsers.lock().unwrap().add(&session, remember, seconds).is_err() {
            return unavailable();
        }
        *slot = None;
        if remember {
            return Reply::json(200, &json!({"remembered":true})).with("Set-Cookie", &cookie(&session, seconds));
        }
        Reply::json(200, &json!({"session":session}))
    }
}
fn revoke_error() -> Reply {
    Reply::json(503, &json!({"error":"Could not revoke browser access. Check server storage and try again."}))
}
fn unavailable() -> Reply {
    Reply::json(503, &json!({"error":"Cannot create a secure session."}))
}

// A project grant has its own signed scope, a short lifetime, and a live
// dependency on the pairing that created it. No caller chooses a subject.
pub(super) fn delegate(app: &super::App, who: &xenolith_core::access::Principal, msg: &Value) -> Option<Reply> {
    use xenolith_core::{
        access::{self, Level, Principal},
        audit,
        paths::AppPaths,
        spaces::{self, SpaceId},
        text::{now_ms, random_hex},
    };
    let Principal::Token { id, subject, .. } = who else { return None };
    let paths = AppPaths::current();
    let now = now_ms();
    let p = access::load(&paths);
    let parent = p.tokens.iter().find(|t| t.id == *id && t.subject == *subject && t.label == "Project broker" && subject.starts_with("client:broker-"))?;
    if !p.allows(who, &SpaceId::local(), Level::Append, now) {
        return None;
    }
    let link = format!("via:{}", xenolith_core::text::hash_text(&parent.revocation, 64));
    let reply = |v: Value| Reply::json(200, &json!({"jsonrpc":"2.0","id":msg["id"],"result":v}));
    let args = &msg["params"];
    if msg["method"] == "xenolith/release" {
        let key = args["id"].as_str()?;
        access::update(&paths, |policy| {
            if let Some(t) = policy.tokens.iter().find(|t| t.label == link && t.id == key) {
                let sub = t.subject.clone();
                policy.tokens.retain(|t| t.id != key);
                policy.revoke(&sub, None);
            }
            Ok(())
        })
        .ok()?;
        return Some(reply(json!({})));
    }
    let hash = args["repository"].as_str()?;
    if hash.len() != 48 || !hash.bytes().all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase()) {
        return None;
    }
    let project = SpaceId::parse(&format!("project:repo-{hash}")).ok()?;
    let (role, level) = match args["mode"].as_str()? {
        "worker" => ("worker", "read"),
        "parent" => ("filing", "append"),
        _ => return None,
    };
    let sub = format!("client:{role}-auto-{}", random_hex(12));
    let scope = access::parse_scope(&format!("ctx:{level}:{project}"))?;
    let until = parent.expires_at.min(now + 600_000);
    let (token, rev, expires) = app.mint(&sub, std::slice::from_ref(&scope), until).ok()?;
    let state = app.state();
    let root = state.wiki_dir.as_ref()?;
    let rec = access::update(&paths, |policy| {
        if policy.current(who, now).is_none()
            || policy.row_level(subject, &parent.scopes, &SpaceId::local(), now) < Some(Level::Append)
            || policy.tokens.iter().filter(|t| t.label == link && t.expires_at > now).count() >= 128
        {
            return Err(xenolith_core::wiki::Error::Wiki("Project delegation unavailable".into()));
        }
        if !spaces::exists(root, &project) {
            spaces::create(root, &project)?;
        }
        policy.grant(&sub, scope.clone(), expires - now, subject, now)?;
        policy.record(&sub, vec![scope], &link, &rev, expires, now)
    })
    .ok()?;
    audit::best_effort(&paths, "token", subject, vec![("subject", json!(sub)), ("space", json!(project.to_string())), ("level", json!(level))]);
    Some(reply(json!({"id":rec.id,"token":token,"expiresAt":expires,"space":project.to_string()})))
}
