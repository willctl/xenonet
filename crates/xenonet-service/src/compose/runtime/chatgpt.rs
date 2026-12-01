//! The ChatGPT sign-in of Codex's runs in a cell, as the credential store
//! keeps it, and what is done to it: kept in pieces, read as one, and
//! replaced by a read-back only if nobody replaced it meanwhile.
//!
//! The store takes secrets of up to 1024 bytes with no quotes or
//! backslashes, and a session (`auth.json`: three JWTs) is several KiB of
//! JSON. So the session is kept as base64url in pieces under the targets
//! `<target> 1`, `<target> 2`, ..., and the one value under `<target>` itself
//! says how many and what they add up to (`chatgpt1:<n>:<hash>`): written
//! last, so a reader never sees a manifest whose pieces are not all there. An
//! API key stays the one value `sk-...` under `<target>`; which of the two
//! is kept is what the first characters say.

use super::wakes::Secrets;
use super::Runtime;
use crate::cells::login::LoginError;
use crate::cells::secret::RunSecret;
use crate::cells::CellRunner;
use base64::Engine as _;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::fmt::Write as _;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;
use xenonet_codex::signin::DevicePrompt;

const MANIFEST: &str = "chatgpt1";
/// A piece's size: under the store's 1024.
const CHUNK: usize = 900;
/// A session is never kept in more pieces than this (64 KiB of JSON at most).
const MAX_PIECES: usize = 100;

/// What Codex's runs sign in with, as kept.
pub enum Kept {
    /// An OpenAI API key.
    Key(String),
    /// A ChatGPT session.
    Session(KeptSession),
}

/// A kept ChatGPT session: the one line of JSON, and the manifest it was read
/// under, which names exactly this copy.
pub struct KeptSession {
    pub json: String,
    pub manifest: String,
}

impl std::fmt::Debug for Kept {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Kept::Key(_) => "Kept::Key(hidden)",
            Kept::Session(_) => "Kept::Session(hidden)",
        })
    }
}

/// How many pieces `len` bytes are kept in, and how long each is.
fn split(len: usize) -> (usize, usize) {
    let count = len.div_ceil(CHUNK).max(1);
    (count, len.div_ceil(count))
}

fn piece_target(target: &str, n: usize) -> String {
    format!("{target} {n}")
}

fn digest(text: &str) -> String {
    Sha256::digest(text.as_bytes()).iter().take(8).fold(String::new(), |mut h, b| {
        let _ = write!(h, "{b:02x}");
        h
    })
}

/// The manifest that names an encoded session.
fn manifest_for(encoded: &str) -> String {
    format!("{MANIFEST}:{}:{}", split(encoded.len()).0, digest(encoded))
}

/// The manifest that names a session's JSON, as `write_session` would make it.
pub fn manifest_of_json(json: &str) -> String {
    manifest_for(&base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(json.as_bytes()))
}

/// What kind of sign-in is kept, said without a token: `{ kind, plan?,
/// lastRefresh? }`, read from the session's own claims and `last_refresh`
/// with no network call.
pub fn describe(s: &Secrets, target: &str) -> Result<Value, String> {
    match read(s, target)? {
        None => Ok(json!({ "kind": null })),
        Some(Kept::Key(_)) => Ok(json!({ "kind": "api-key" })),
        Some(Kept::Session(k)) => {
            let (_, session) = xenonet_codex::signin::check_session(&k.json)?;
            Ok(json!({ "kind": "chatgpt", "plan": session.plan, "lastRefresh": session.last_refresh }))
        }
    }
}

/// What is kept under `target`: None when nothing, or the key or session.
pub fn read(s: &Secrets, target: &str) -> Result<Option<Kept>, String> {
    let Some(head) = s.get(target)?.filter(|h| !h.is_empty()) else { return Ok(None) };
    if head.starts_with("sk-") {
        return Ok(Some(Kept::Key(head)));
    }
    let damaged = || "the ChatGPT sign-in kept for Codex's runs is damaged: sign in again with xenonet runs sign-in --app codex".to_owned();
    let mut parts = head.splitn(3, ':');
    let (Some(MANIFEST), Some(n), Some(want)) = (parts.next(), parts.next(), parts.next()) else { return Err(damaged()) };
    let n: usize = n.parse().map_err(|_| damaged())?;
    if n == 0 || n > MAX_PIECES {
        return Err(damaged());
    }
    let mut encoded = String::new();
    for i in 1..=n {
        encoded.push_str(&s.get(&piece_target(target, i))?.ok_or_else(damaged)?);
    }
    if digest(&encoded) != want {
        return Err(damaged());
    }
    let bytes = base64::engine::general_purpose::URL_SAFE_NO_PAD.decode(encoded.as_bytes()).map_err(|_| damaged())?;
    let json = String::from_utf8(bytes).map_err(|_| damaged())?;
    Ok(Some(Kept::Session(KeptSession { json, manifest: head })))
}

/// Keeps `json` (one line) as the session under `target`, replacing what is
/// there. Returns the manifest that now names it. Pieces left over from a
/// longer one are removed.
pub fn write_session(s: &Secrets, target: &str, json: &str, comment: &str) -> Result<String, String> {
    let encoded = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(json.as_bytes());
    // Equal pieces: the store refuses a secret of fewer than 8 bytes, which a short last piece would be.
    let size = split(encoded.len()).1.max(1);
    let pieces: Vec<&str> = encoded.as_bytes().chunks(size).map(|c| std::str::from_utf8(c).unwrap_or_default()).collect();
    if pieces.is_empty() || pieces.len() > MAX_PIECES {
        return Err("that is not a sign-in that can be kept".into());
    }
    let old = old_pieces(s, target);
    for (i, piece) in pieces.iter().enumerate() {
        s.set(&piece_target(target, i + 1), piece, comment).map_err(|e| format!("your credential store didn't keep it: {e}"))?;
    }
    let manifest = manifest_for(&encoded);
    s.set(target, &manifest, comment).map_err(|e| format!("your credential store didn't keep it: {e}"))?;
    for i in (pieces.len() + 1)..=old {
        let _ = s.remove(&piece_target(target, i));
    }
    Ok(manifest)
}

fn old_pieces(s: &Secrets, target: &str) -> usize {
    s.get(target).ok().flatten().and_then(|h| h.split(':').nth(1).and_then(|n| n.parse::<usize>().ok())).unwrap_or(0).min(MAX_PIECES)
}

/// Takes out whatever is kept under `target`, pieces and all. True when there was something.
pub fn forget(s: &Secrets, target: &str) -> Result<bool, String> {
    let pieces = old_pieces(s, target);
    let had = s.remove(target)?;
    for i in 1..=pieces {
        let _ = s.remove(&piece_target(target, i));
    }
    Ok(had)
}

/// Replaces the kept session with `json` only if the store still holds the
/// copy the run was handed (`handed`, by its manifest): a compare and swap.
/// False when it has changed meanwhile, in which case nothing was written.
pub fn swap(s: &Secrets, target: &str, handed: &str, json: &str, comment: &str) -> Result<bool, String> {
    if s.get(target)?.as_deref() != Some(handed) {
        return Ok(false);
    }
    write_session(s, target, json, comment)?;
    Ok(true)
}

// ---------- one user of a sign-in at a time ----------

/// What a second use of a ChatGPT sign-in is told: two users of one refresh
/// token sign it out ("serialize refreshes for the same session").
pub const BUSY: &str = "Codex's ChatGPT sign-in is in use (a run, a sign-in or a sign-out): two users of one session would sign it out, so wait for that to end and try again";

/// Held while a run, a sign-in or a sign-out uses the kept ChatGPT session;
/// released when dropped, however that happens.
pub struct SessionLock(Arc<AtomicBool>);

impl SessionLock {
    pub fn take(flag: &Arc<AtomicBool>) -> Option<SessionLock> {
        flag.compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst).ok().map(|_| SessionLock(flag.clone()))
    }
}

impl Drop for SessionLock {
    fn drop(&mut self) {
        self.0.store(false, Ordering::SeqCst);
    }
}

// ---------- the device sign-in ----------

/// What a finished sign-in says, with no token in it.
#[derive(Debug, Clone)]
pub struct Done {
    pub plan: Option<String>,
    pub last_refresh: Option<u64>,
    pub words: Vec<String>,
}

#[derive(Default)]
struct DeviceState {
    prompt: Option<DevicePrompt>,
    outcome: Option<Result<Done, String>>,
}

/// A device sign-in as the route sees it: the prompt when Codex prints it,
/// and the outcome when it ends.
#[derive(Default)]
pub struct DeviceFlow {
    state: Mutex<DeviceState>,
    cv: Condvar,
}

/// What the person is told when ChatGPT's device code setting is off.
pub const NOT_ENABLED: &str = "ChatGPT says device code login is not enabled for this account: turn on \"Enable device code login\" in ChatGPT's security settings (chatgpt.com, Settings, Security), then run xenonet runs sign-in --app codex again";

impl DeviceFlow {
    fn lock(&self) -> std::sync::MutexGuard<'_, DeviceState> {
        self.state.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn prompted(&self, p: DevicePrompt) {
        self.lock().prompt = Some(p);
        self.cv.notify_all();
    }

    fn finished(&self, outcome: Result<Done, String>) {
        self.lock().outcome = Some(outcome);
        self.cv.notify_all();
    }

    /// Whether it has not ended.
    pub fn running(&self) -> bool {
        self.lock().outcome.is_none()
    }

    /// Waits until the prompt is there or the sign-in has ended.
    fn wait_for(&self, how_long: Duration, ready: impl Fn(&DeviceState) -> bool) -> std::sync::MutexGuard<'_, DeviceState> {
        let guard = self.lock();
        self.cv.wait_timeout_while(guard, how_long, |s| !ready(s)).map_or_else(|e| e.into_inner().0, |(g, _)| g)
    }

    /// The prompt, or why there is none.
    pub fn prompt(&self, how_long: Duration) -> Result<Value, String> {
        let s = self.wait_for(how_long, |s| s.prompt.is_some() || s.outcome.is_some());
        if let Some(p) = &s.prompt {
            return Ok(json!({ "app": "codex", "link": p.link, "code": p.code, "minutes": xenonet_codex::signin::DEVICE_MINUTES }));
        }
        match &s.outcome {
            Some(Err(why)) => Err(why.clone()),
            _ => Err("Codex's login did not print its code yet: try again in a moment".into()),
        }
    }

    /// The outcome, or `{ pending: true }` when it hasn't ended yet.
    pub fn outcome(&self, how_long: Duration, store: &str) -> Result<Value, String> {
        let s = self.wait_for(how_long, |s| s.outcome.is_some());
        match &s.outcome {
            None => Ok(json!({ "app": "codex", "pending": true })),
            Some(Err(why)) => Err(why.clone()),
            Some(Ok(d)) => {
                let mut out = json!({ "app": "codex", "signedIn": true, "kind": "chatgpt", "store": store, "plan": d.plan, "lastRefresh": d.last_refresh });
                if !d.words.is_empty() {
                    out["words"] = json!(d.words);
                }
                Ok(out)
            }
        }
    }
}

/// Starts a device sign-in in the background and returns what the route
/// follows: the lock is held until it ends. The session it gets replaces
/// what is kept (a key, or the session before, which the login revokes).
pub fn begin(runner: Arc<CellRunner>, wall: adytum::Wall, secrets: Arc<Secrets>, target: &'static str, lock: SessionLock) -> Arc<DeviceFlow> {
    let flow = Arc::new(DeviceFlow::default());
    let thread_flow = flow.clone();
    std::thread::spawn(move || {
        let _held = lock;
        let old = match read(&secrets, target) {
            Ok(Some(Kept::Session(k))) => Some(RunSecret::holding(k.json.clone(), xenonet_codex::signin::tokens_of(&k.json))),
            _ => None,
        };
        let outcome = match runner.chatgpt_login(&wall, old.as_ref(), &mut |p| thread_flow.prompted(p)) {
            Ok(done) => match write_session(&secrets, target, &done.line, "Codex's ChatGPT sign-in for the runs XenoNet makes in a cell") {
                Ok(_) => {
                    let mut words = Vec::new();
                    if done.old_revoked == Some(false) {
                        words.push("the sign-in this replaced could not be revoked: sign out other sessions at chatgpt.com if it should stop working".to_owned());
                    }
                    Ok(Done { plan: done.session.plan.clone(), last_refresh: done.session.last_refresh, words })
                }
                Err(why) => Err(why),
            },
            Err(LoginError::NotEnabled) => Err(NOT_ENABLED.to_owned()),
            Err(LoginError::Failed(why)) => Err(why),
        };
        thread_flow.finished(outcome);
    });
    flow
}

/// What a run's read-back comes to: the kept session replaced by the
/// refreshed one if it is the same login and the store still holds the copy
/// the run was handed; otherwise the refreshed copy is dropped, and revoked
/// when it was a login that is not the kept one's. Words for the log.
pub fn settle(s: &Secrets, target: &str, handed: &KeptSession, back: Option<String>, revoke: &dyn Fn(&str) -> bool) -> String {
    let Some(back) = back else { return "Codex wrote no new session, so the kept one stands".into() };
    let Ok((line, new)) = xenonet_codex::signin::check_session(&back) else { return "what Codex left of its session was not a ChatGPT sign-in, so it was dropped".into() };
    let Ok((_, old)) = xenonet_codex::signin::check_session(&handed.json) else { return "the session the run was handed can't be read, so nothing was swapped".into() };
    if !new.same_login(&old) {
        let revoked = revoke(&line);
        return format!("Codex left the sign-in of another account or user, so it was dropped{}", if revoked { " and revoked" } else { "" });
    }
    if line == handed.json {
        return "the session was not refreshed".into();
    }
    match swap(s, target, &handed.manifest, &line, "Codex's ChatGPT sign-in for the runs XenoNet makes in a cell") {
        Ok(true) => "the session Codex refreshed is kept".into(),
        Ok(false) => {
            let revoked = revoke(&line);
            format!("the kept sign-in changed while the run was going, so the refreshed copy was dropped{}", if revoked { " and revoked" } else { "" })
        }
        Err(why) => format!("the refreshed session could not be kept: {why}"),
    }
}

/// Signs the kept session out and forgets it: revoked in a throwaway cell
/// (Codex exits 0 when the revoke fails, so its warning is what is read),
/// then deleted whatever happened. `revoked` is None when no session was
/// kept or its cell could not start, and the words say what the person can do
/// when it did not happen.
pub fn forget_with_revoke(runner: &CellRunner, wall: &adytum::Wall, s: &Secrets, target: &str) -> Value {
    let (revoked, words) = match read(s, target) {
        Ok(Some(Kept::Session(k))) => match runner.chatgpt_logout(wall, &RunSecret::holding(k.json.clone(), xenonet_codex::signin::tokens_of(&k.json))) {
            Ok(true) => (Some(true), None),
            Ok(false) => (Some(false), Some("ChatGPT's revoke did not go through: sign out other sessions at chatgpt.com (which signs your own Codex out too) if this sign-in should stop working".to_owned())),
            Err(e) => (None, Some(format!("the cell to revoke it in could not start ({e}): sign out other sessions at chatgpt.com (which signs your own Codex out too) if this sign-in should stop working"))),
        },
        _ => (None, None),
    };
    let _ = forget(s, target);
    let mut out = json!({ "app": "codex", "signedIn": false, "store": s.kind(), "revoked": revoked });
    if let Some(w) = words {
        out["words"] = json!(w);
    }
    out
}

/// `xenonet runs sign-in --app codex` and its kin, for the ChatGPT sign-in:
/// `device-start` (the link and code), `device-wait` (the outcome, or
/// pending), `forget` (revoked first), `sign-in` with a pasted key (which
/// replaces a ChatGPT sign-in, revoking it) and `status`.
pub fn codex_sign_in(w: &Runtime, action: &str, pasted: &str) -> Result<Value, (u16, String)> {
    let target = xenonet_engine::delivery::starts::sign_in_target("codex").ok_or((400, "codex has no sign-in of XenoNet's to keep".to_owned()))?;
    let busy = || (409, BUSY.to_owned());
    match action {
        "device-start" => {
            if let Some(flow) = w.starts.device.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone() {
                if flow.running() {
                    return flow.prompt(Duration::from_secs(5)).map_err(|why| (409, why));
                }
            }
            let lock = SessionLock::take(&w.starts.codex_lock).ok_or_else(busy)?;
            let runner = crate::compose::runtime::cellruns::runner(w).map_err(|why| (409, why))?;
            let wall = crate::compose::runtime::cellruns::wall_of(w).map_err(|why| (409, why))?;
            let flow = begin(runner, wall, Arc::new(crate::compose::runtime::starts::secrets(w)), target, lock);
            *w.starts.device.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(flow.clone());
            w.log("info", "runs.sign-in", "a ChatGPT sign-in for XenoNet's Codex runs was started in a cell of its own");
            flow.prompt(Duration::from_secs(120)).map_err(|why| (409, why))
        }
        "device-wait" => {
            let flow = w
                .starts
                .device
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .clone()
                .ok_or((400, "no ChatGPT sign-in is waiting for its code: run xenonet runs sign-in --app codex".to_owned()))?;
            let out = flow.outcome(Duration::from_secs(50), crate::compose::runtime::starts::secrets(w).kind()).map_err(|why| (409, why))?;
            if out["signedIn"] == json!(true) {
                w.log("info", "runs.sign-in", "a ChatGPT sign-in for XenoNet's Codex runs is kept");
            }
            Ok(out)
        }
        "forget" => {
            let lock = SessionLock::take(&w.starts.codex_lock).ok_or_else(busy)?;
            let secrets = crate::compose::runtime::starts::secrets(w);
            let kept_session = matches!(read(&secrets, target), Ok(Some(Kept::Session(_))));
            let out = match (kept_session, crate::compose::runtime::cellruns::runner(w), crate::compose::runtime::cellruns::wall_of(w)) {
                (true, Ok(runner), Ok(wall)) => forget_with_revoke(&runner, &wall, &secrets, target),
                (true, _, _) => {
                    let _ = forget(&secrets, target);
                    json!({ "app": "codex", "signedIn": false, "store": secrets.kind(), "revoked": null, "words": "no cell could be made to revoke it in: sign out other sessions at chatgpt.com (which signs your own Codex out too) if this sign-in should stop working" })
                }
                (false, _, _) => return super::starts::sign_in_with(w, "codex", "forget", pasted),
            };
            drop(lock);
            w.log("info", "runs.sign-in", "XenoNet forgot its Codex runs' sign-in");
            Ok(out)
        }
        "sign-in" => {
            let lock = SessionLock::take(&w.starts.codex_lock).ok_or_else(busy)?;
            // A key is checked before anything is revoked.
            xenonet_engine::delivery::starts::codex_key(pasted).map_err(|why| (400, why))?;
            let secrets = crate::compose::runtime::starts::secrets(w);
            if matches!(read(&secrets, target), Ok(Some(Kept::Session(_)))) {
                if let (Ok(runner), Ok(wall)) = (crate::compose::runtime::cellruns::runner(w), crate::compose::runtime::cellruns::wall_of(w)) {
                    let _ = forget_with_revoke(&runner, &wall, &secrets, target);
                }
            }
            let out = super::starts::sign_in_with(w, "codex", "sign-in", pasted);
            drop(lock);
            out
        }
        _ => super::starts::sign_in_with(w, "codex", action, pasted),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;
    use xenonet_actors::secret_store::MemorySecrets;

    fn store() -> Secrets {
        Secrets::Memory(Mutex::new(MemorySecrets::default()))
    }

    /// A made-up session of about `n` bytes of one line of JSON, with quotes and braces as a real one has.
    fn session(n: usize, tag: &str) -> String {
        format!("{{\"auth_mode\":\"chatgpt\",\"tokens\":{{\"refresh_token\":\"{tag}\",\"id_token\":\"{}\"}}}}", "made-up.".repeat(n / 8))
    }

    const T: &str = "XenoNet/Codex runs";

    #[test]
    fn a_session_far_over_the_stores_limit_is_kept_in_pieces_and_read_back_whole() {
        let s = store();
        let json = session(6000, "refresh-one");
        let manifest = write_session(&s, T, &json, "a session").expect("kept");
        assert!(manifest.starts_with("chatgpt1:") && manifest.split(':').nth(1).and_then(|n| n.parse::<usize>().ok()).is_some_and(|n| n >= 8), "{manifest}");
        assert_eq!(s.get(T).expect("get").as_deref(), Some(manifest.as_str()));
        for i in 1..=8 {
            let piece = s.get(&piece_target(T, i)).expect("get").expect("a piece");
            assert!(piece.len() <= 900 && !piece.contains(['"', '\\']), "{i}");
        }
        match read(&s, T).expect("read").expect("kept") {
            Kept::Session(k) => assert_eq!((k.json, k.manifest), (json, manifest)),
            Kept::Key(_) => panic!("a session"),
        }
        assert!(!format!("{:?}", read(&s, T).expect("read")).contains("refresh-one"));
    }

    #[test]
    fn a_key_is_the_one_value_and_nothing_kept_is_none() {
        let s = store();
        assert!(read(&s, T).expect("read").is_none());
        s.set(T, "sk-made-up-codex-key-0123456789", "a key").expect("set");
        assert!(matches!(read(&s, T).expect("read"), Some(Kept::Key(k)) if k == "sk-made-up-codex-key-0123456789"));
    }

    #[test]
    fn a_damaged_session_is_an_error_in_words_and_never_a_partial_one() {
        let s = store();
        write_session(&s, T, &session(3000, "refresh-one"), "x").expect("kept");
        // A missing piece, a changed piece, a manifest that isn't one.
        s.remove(&piece_target(T, 2)).expect("remove");
        assert!(read(&s, T).expect_err("damaged").contains("damaged"));
        let s = store();
        write_session(&s, T, &session(3000, "refresh-one"), "x").expect("kept");
        s.set(&piece_target(T, 1), "AAAAAAAAAA", "x").expect("set");
        assert!(read(&s, T).is_err());
        s.set(T, "chatgpt1:0:abc", "x").expect("set");
        assert!(read(&s, T).is_err());
        s.set(T, "something-else-entirely", "x").expect("set");
        assert!(read(&s, T).is_err());
    }

    #[test]
    fn a_shorter_session_leaves_none_of_a_longer_ones_pieces_and_forget_takes_out_all() {
        let s = store();
        write_session(&s, T, &session(6000, "a"), "x").expect("kept");
        write_session(&s, T, &session(1500, "b"), "x").expect("kept");
        let n: usize = s.get(T).expect("get").expect("head").split(':').nth(1).and_then(|n| n.parse().ok()).expect("n");
        assert!(n < 5 && s.get(&piece_target(T, n + 1)).expect("get").is_none(), "{n}");
        assert!(forget(&s, T).expect("forget"));
        for i in 0..=n + 1 {
            assert!(s.get(&if i == 0 { T.to_owned() } else { piece_target(T, i) }).expect("get").is_none(), "{i}");
        }
        assert!(!forget(&s, T).expect("forget"), "nothing left to forget");
    }

    #[test]
    fn a_swap_replaces_the_session_only_if_the_store_still_holds_the_copy_that_was_handed_out() {
        let s = store();
        let m1 = write_session(&s, T, &session(2000, "one"), "x").expect("kept");
        let two = session(2000, "two");
        assert!(swap(&s, T, &m1, &two, "x").expect("swap"), "unchanged: replaced");
        assert!(matches!(read(&s, T).expect("read"), Some(Kept::Session(k)) if k.json == two));
        // The person signed in again while the run was going: the refreshed copy is dropped.
        let m2 = s.get(T).expect("get").expect("head");
        let three = session(2000, "three");
        write_session(&s, T, &three, "x").expect("signed in again");
        assert!(!swap(&s, T, &m2, &session(2000, "four"), "x").expect("swap"));
        assert!(matches!(read(&s, T).expect("read"), Some(Kept::Session(k)) if k.json == three), "what the person kept is what is there");
        // Nothing kept now: nothing to swap into.
        forget(&s, T).expect("forget");
        assert!(!swap(&s, T, &m2, &two, "x").expect("swap"));
        assert!(read(&s, T).expect("read").is_none());
    }
}
