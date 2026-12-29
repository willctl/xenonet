//! Browser sign-in. A code is single-use, held in memory and replaced on
//! reissue. Sessions expire independently and never work as MCP grants.
use super::{Reply, Request, owner};
use serde_json::{Value, json};
use std::sync::Mutex;
use std::time::{Duration, Instant};

#[derive(Default)]
pub(super) struct Pairs {
    client: Mutex<Option<(String, Instant, bool)>>,
    code: Mutex<Option<(String, Instant)>>,
    browsers: Mutex<Vec<(String, Instant)>>,
}

impl Pairs {
    pub(super) fn client_code(&self, req: &Request) -> Reply {
        let body = req.body().ok().and_then(|b| serde_json::from_slice::<Value>(b).ok()).unwrap_or_default();
        let append = match body["access"].as_str() {
            Some("read") => false,
            Some("append") => true,
            _ => return Reply::json(400, &json!({"error":"Choose read or append."})),
        };
        let Ok(random) = owner::secret() else { return unavailable() };
        let code = format!("xl_app_{}", &random[..32]);
        *self.client.lock().unwrap() = Some((code.clone(), Instant::now() + Duration::from_secs(300), append));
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
        let Some((code, until, append)) = slot.as_ref() else { return fail() };
        if *until <= Instant::now() || !owner::matches(code, shown) {
            return fail();
        }
        let level = if *append { "append" } else { "read" };
        *slot = None;
        drop(slot);
        let Some(scope) = access::parse_scope(&format!("ctx:{level}:machine:local")) else { return unavailable() };
        let Ok(id) = owner::secret() else { return unavailable() };
        let subject = format!("client:device-{}", &id[..16]);
        let now = now_ms();
        let Ok((token, revocation, expires)) = app.mint(&subject, std::slice::from_ref(&scope), now + 30 * 86400000) else { return unavailable() };
        let paths = AppPaths::current();
        let Ok(rec) = access::update(&paths, |p| {
            p.grant(&subject, scope.clone(), expires - now, "owner", now)?;
            p.record(&subject, vec![scope], "Paired app", &revocation, expires, now)
        }) else {
            return unavailable();
        };
        audit::best_effort(&paths, "token", "owner", vec![("subject", json!(subject)), ("level", json!(level)), ("revocation", json!(revocation))]);
        Reply::json(200, &json!({"jsonrpc":"2.0","id":1,"result":{"token":token,"id":rec.id,"expiresAt":expires}}))
    }
    pub(super) fn issue(&self) -> Reply {
        let Ok(mut code) = owner::secret() else { return unavailable() };
        code.truncate(32);
        *self.code.lock().unwrap() = Some((code.clone(), Instant::now() + Duration::from_secs(300)));
        Reply::json(200, &json!({"code":code}))
    }
    pub(super) fn revoke(&self, key: &str) {
        self.browsers.lock().unwrap().retain(|(real, _)| !owner::matches(real, key));
    }
    pub(super) fn valid(&self, key: &str) -> bool {
        self.browsers.lock().unwrap().iter().any(|(real, until)| *until > Instant::now() && owner::matches(real, key))
    }
    pub(super) fn exchange(&self, req: &Request) -> Reply {
        let body = req.body().ok().filter(|b| b.len() < 512).and_then(|b| serde_json::from_slice::<Value>(b).ok()).unwrap_or_default();
        let shown = body["code"].as_str().unwrap_or("");
        let mut slot = self.code.lock().unwrap();
        if !slot.as_ref().is_some_and(|(code, until)| *until > Instant::now() && owner::matches(code, shown)) {
            return Reply::json(401, &json!({"error":"Invalid or expired code. Request a new code."}));
        }
        let Ok(session) = owner::secret() else { return unavailable() };
        *slot = None;
        let mut sessions = self.browsers.lock().unwrap();
        sessions.retain(|(_, until)| *until > Instant::now());
        if sessions.len() >= 32 {
            sessions.remove(0);
        }
        sessions.push((session.clone(), Instant::now() + Duration::from_secs(12 * 3600)));
        Reply::json(200, &json!({"session":session}))
    }
}
fn unavailable() -> Reply {
    Reply::json(503, &json!({"error":"Cannot create a secure session."}))
}
