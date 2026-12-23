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
use crate::cells::CellRunner;
use base64::Engine as _;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::fmt::Write as _;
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

/// The target of piece `n` of the generation `generation`: a generation is a
/// session's own pieces, named by what they add up to, so writing the next
/// one never touches the pieces the manifest in force names.
fn piece_target(target: &str, generation: &str, n: usize) -> String {
    format!("{target} {generation} {n}")
}

/// The target of the index of generations that have pieces in the store.
fn index_target(target: &str) -> String {
    format!("{target} index")
}

/// The generation a manifest names: the first characters of its digest.
fn generation_of(manifest: &str) -> Option<(String, usize)> {
    let mut parts = manifest.splitn(3, ':');
    let (Some(MANIFEST), Some(n), Some(hash)) = (parts.next(), parts.next(), parts.next()) else { return None };
    let n: usize = n.parse().ok().filter(|n| (1..=MAX_PIECES).contains(n))?;
    (hash.len() >= 8).then(|| (hash[..8].to_owned(), n))
}

/// Every generation that may have pieces in the store: the ones the index
/// lists (a write puts a generation there before its first piece, so a write
/// that stopped is on it) and the one the manifest in force names.
fn generations(s: &Secrets, target: &str) -> Vec<(String, usize)> {
    let mut all: Vec<(String, usize)> = s
        .get(&index_target(target))
        .ok()
        .flatten()
        .map(|v| v.split(',').filter_map(|e| e.split_once(':')).filter_map(|(g, n)| Some((g.to_owned(), n.parse::<usize>().ok()?.min(MAX_PIECES)))).collect())
        .unwrap_or_default();
    if let Some(current) = s.get(target).ok().flatten().as_deref().and_then(generation_of) {
        if !all.contains(&current) {
            all.push(current);
        }
    }
    all
}

fn index_value(gens: &[(String, usize)]) -> String {
    gens.iter().map(|(g, n)| format!("{g}:{n}")).collect::<Vec<_>>().join(",")
}

fn remove_generation(s: &Secrets, target: &str, (generation, n): &(String, usize)) {
    for i in 1..=*n {
        let _ = s.remove(&piece_target(target, generation, i));
    }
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
    let (generation, _) = generation_of(&head).ok_or_else(damaged)?;
    let mut encoded = String::new();
    for i in 1..=n {
        encoded.push_str(&s.get(&piece_target(target, &generation, i))?.ok_or_else(damaged)?);
    }
    if digest(&encoded) != want {
        return Err(damaged());
    }
    let bytes = base64::engine::general_purpose::URL_SAFE_NO_PAD.decode(encoded.as_bytes()).map_err(|_| damaged())?;
    let json = String::from_utf8(bytes).map_err(|_| damaged())?;
    Ok(Some(Kept::Session(KeptSession { json, manifest: head })))
}

/// `read`, but a read that finds the sign-in damaged waits a moment for the lock first, since it may
/// be a write (a sign-in, a run's swap) in the middle of its steps, and reads again once the
/// lock is free. A sign-in that is damaged for good is still said to be.
pub fn read_settled(s: &Secrets, target: &str, lock: &std::path::Path, wait: Duration) -> Result<Option<Kept>, String> {
    match read(s, target) {
        Ok(kept) => Ok(kept),
        Err(_) => {
            let until = std::time::Instant::now() + wait;
            let held = loop {
                if let Some(held) = SessionLock::take_at(lock) {
                    break Some(held);
                }
                if std::time::Instant::now() >= until {
                    break None;
                }
                std::thread::sleep(Duration::from_millis(50));
            };
            let again = read(s, target);
            drop(held);
            again
        }
    }
}

/// A session's pieces, written, and not yet named by a manifest.
pub struct Staged {
    manifest: String,
    generation: String,
    pieces: usize,
}

/// First half of keeping a session: its generation goes on the index, then
/// its pieces are written. Until the manifest names them nothing reads them,
/// so a write that stops here leaves what was kept whole, and the index says
/// where the pieces it left are.
pub fn stage_session(s: &Secrets, target: &str, json: &str, comment: &str) -> Result<Staged, String> {
    let encoded = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(json.as_bytes());
    // Equal pieces: the store refuses a secret of fewer than 8 bytes, which a short last piece would be.
    let size = split(encoded.len()).1.max(1);
    let pieces: Vec<&str> = encoded.as_bytes().chunks(size).map(|c| std::str::from_utf8(c).unwrap_or_default()).collect();
    if pieces.is_empty() || pieces.len() > MAX_PIECES {
        return Err("that is not a sign-in that can be kept".into());
    }
    let manifest = manifest_for(&encoded);
    let (generation, count) = generation_of(&manifest).ok_or("that is not a sign-in that can be kept")?;
    let kept = |e: String| format!("your credential store didn't keep it: {e}");
    let mut gens = generations(s, target);
    if !gens.contains(&(generation.clone(), count)) {
        gens.push((generation.clone(), count));
    }
    s.set(&index_target(target), &index_value(&gens), comment).map_err(kept)?;
    for (i, piece) in pieces.iter().enumerate() {
        s.set(&piece_target(target, &generation, i + 1), piece, comment).map_err(kept)?;
    }
    Ok(Staged { manifest, generation, pieces: count })
}

/// Second half, first step: the manifest names the generation, the one write
/// that makes it the session.
pub fn publish_manifest(s: &Secrets, target: &str, staged: &Staged, comment: &str) -> Result<String, String> {
    s.set(target, &staged.manifest, comment).map_err(|e| format!("your credential store didn't keep it: {e}"))?;
    Ok(staged.manifest.clone())
}

/// Second half, last step: every other generation is deleted and the index
/// says only this one is left. A write that stopped before it leaves old
/// pieces the index still lists, for the next write or a forget to sweep.
pub fn sweep_generations(s: &Secrets, target: &str, staged: &Staged, comment: &str) -> Result<(), String> {
    let mine = (staged.generation.clone(), staged.pieces);
    for gen in generations(s, target).into_iter().filter(|g| g.0 != mine.0) {
        remove_generation(s, target, &gen);
    }
    s.set(&index_target(target), &index_value(std::slice::from_ref(&mine)), comment).map(drop).map_err(|e| format!("your credential store didn't keep it: {e}"))
}

/// Keeps `json` (one line) as the session under `target`, replacing what is
/// there, in steps that are safe to stop between (`stage_session`,
/// `publish_manifest`, `sweep_generations`). Returns the manifest that now names it.
pub fn write_session(s: &Secrets, target: &str, json: &str, comment: &str) -> Result<String, String> {
    let staged = stage_session(s, target, json, comment)?;
    let manifest = publish_manifest(s, target, &staged, comment)?;
    // The session is kept once the manifest is: a sweep the store refuses leaves old pieces the index
    // still lists, for the next write or a forget to take out, and is not a failed write.
    let _ = sweep_generations(s, target, &staged, comment);
    Ok(manifest)
}

/// Takes out whatever is kept under `target`: the manifest, the index and every
/// generation's pieces, those of a write that stopped included. True when there was something.
pub fn forget(s: &Secrets, target: &str) -> Result<bool, String> {
    let gens = generations(s, target);
    let had = s.remove(target)?;
    for gen in &gens {
        remove_generation(s, target, gen);
    }
    let indexed = s.remove(&index_target(target)).unwrap_or(false);
    Ok(had || indexed)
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

/// Held while a run, a sign-in or a sign-out uses the kept ChatGPT session:
/// an OS lock (`flock`) on a file in Adytum's folder, which every XenoNet of
/// the person shares as it shares the credential store, so an installed
/// service and a dev one can't use one refresh token at once. Released when
/// dropped, and by the system if the process dies.
pub struct SessionLock(std::fs::File);

impl Drop for SessionLock {
    /// Closing the file isn't enough: a program this service was starting at
    /// that moment has a copy of it until it runs, which would keep the lock.
    fn drop(&mut self) {
        let _ = self.0.unlock();
    }
}

impl SessionLock {
    /// The lock file: in Adytum's own folder (where the cells are, the same for
    /// every instance). With no such folder (neither ADYTUM_HOME nor HOME) there is
    /// no lock, and so no sign-in to use: a lock in a folder only this
    /// process shares would not keep two XenoNets apart.
    pub fn default_path() -> Result<std::path::PathBuf, String> {
        Self::path_in(adytum::home())
    }

    /// The lock file in `home`, or why there is none.
    pub fn path_in(home: Option<std::path::PathBuf>) -> Result<std::path::PathBuf, String> {
        home.map(|h| h.join("xn-codex-session.lock")).ok_or_else(|| {
            "Adytum's folder can't be found (neither ADYTUM_HOME nor HOME is set), so there is nowhere for the lock that keeps two users of Codex's ChatGPT sign-in apart: set one of them".to_owned()
        })
    }

    /// The lock at `path`, or None when someone holds it. The file is the person's alone (0600).
    pub fn take_at(path: &std::path::Path) -> Option<SessionLock> {
        let mut opts = std::fs::OpenOptions::new();
        opts.create(true).truncate(false).read(true).write(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let file = opts.open(path).ok()?;
        file.try_lock().ok().map(|()| SessionLock(file))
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

/// What the person is told when ChatGPT's device code setting is off. The
/// setting isn't quoted by its label: guides give it more than one, and
/// OpenAI's own page couldn't be read to say which holds now.
pub const NOT_ENABLED: &str = "ChatGPT says device code login is not enabled for this account: turn on device code sign-in in ChatGPT's security settings (chatgpt.com, Settings, Security; in a workspace its admin may have to), then run xenonet runs sign-in --app codex again";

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

/// Revokes a session at OpenAI: Ok when the answer was a success.
pub type Revoke = Arc<dyn Fn(&str) -> Result<(), String> + Send + Sync>;

/// Revokes a session with a request of this service's own (`cells/revoke.rs`).
pub fn real_revoke() -> Revoke {
    Arc::new(crate::cells::revoke::revoke_session)
}

/// Starts a device sign-in in the background and returns what the route
/// follows: the lock is held until it ends. The login starts with an empty
/// home, so one that does not finish leaves what was kept as it was. The
/// session it gets replaces what was kept (a key, or the session before),
/// and only then is the session before revoked, with words if that did not
/// go through.
pub fn begin(runner: Arc<CellRunner>, wall: adytum::Wall, secrets: Arc<Secrets>, target: &'static str, lock: SessionLock, revoke: Revoke) -> Arc<DeviceFlow> {
    let flow = Arc::new(DeviceFlow::default());
    let thread_flow = flow.clone();
    std::thread::spawn(move || {
        // Whatever happens in it, the flow ends in words and the lock is let go: a panic is a sign-in that stopped.
        let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let old = match read(&secrets, target) {
                Ok(Some(Kept::Session(k))) => Some(k.json),
                _ => None,
            };
            match runner.chatgpt_login(&wall, &mut |p| thread_flow.prompted(p)) {
                Ok(done) => match write_session(&secrets, target, &done.line, "Codex's ChatGPT sign-in for the runs XenoNet makes in a cell") {
                    Ok(_) => {
                        let mut words = Vec::new();
                        if let Some(old) = old.filter(|o| *o != done.line) {
                            if revoke(&old).is_err() {
                                words.push(NOT_REVOKED.to_owned());
                            }
                        }
                        Ok(Done { plan: done.session.plan.clone(), last_refresh: done.session.last_refresh, words })
                    }
                    Err(why) => Err(why),
                },
                Err(LoginError::NotEnabled) => Err(NOT_ENABLED.to_owned()),
                Err(LoginError::Failed(why)) => Err(why),
            }
        }))
        .unwrap_or_else(|_| Err("the sign-in stopped unexpectedly: what was kept before is as it was, so sign in again if Codex says it is signed out".to_owned()));
        // Before the outcome is told: who hears it may sign in again at once.
        drop(lock);
        thread_flow.finished(outcome);
    });
    flow
}

/// What the person is told when a sign-in could not be revoked at OpenAI.
pub const NOT_REVOKED: &str =
    "OpenAI did not take the revoke of the sign-in this replaced: sign out other sessions at chatgpt.com (which signs your own Codex out too) if it should stop working";

/// What a run's read-back comes to: the kept session replaced by the
/// refreshed one if it is the same login and the store still holds the copy
/// the run was handed; otherwise the refreshed copy is dropped, and revoked
/// when it was a login that is not the kept one's. Words for the log.
pub fn settle(s: &Secrets, target: &str, handed: &KeptSession, back: Option<String>, revoke: &dyn Fn(&str) -> bool) -> String {
    let Some(back) = back else {
        return "no refreshed session was read back (Codex may not have refreshed it, or the file could not be read): the kept session is as it was, and if it was refreshed it may need a new sign-in (a run that says it is signed out: sign in again)".into();
    };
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

/// Signs the kept session out and forgets it: revoked at OpenAI by this
/// service (the answer's status is read), then deleted whatever the revoke
/// came to. `revoked` is None when no session was kept, and false (with
/// words) when one was and was not revoked, a damaged one included. A delete
/// the store refuses is an error, not "signed out".
pub fn forget_with_revoke(s: &Secrets, target: &str, revoke: &Revoke) -> Result<Value, (u16, String)> {
    let (revoked, words) = match read(s, target) {
        Ok(Some(Kept::Session(k))) => match revoke(&k.json) {
            Ok(()) => (Some(true), None),
            Err(why) => (Some(false), Some(format!("{NOT_REVOKED} ({why})"))),
        },
        // A session was there and can't be read, so it can't be revoked.
        Err(why) => (Some(false), Some(format!("{NOT_REVOKED} ({why})"))),
        Ok(_) => (None, None),
    };
    forget(s, target).map_err(|e| (500, format!("your credential store didn't delete it: {e}")))?;
    let mut out = json!({ "app": "codex", "signedIn": false, "store": s.kind(), "revoked": revoked });
    if let Some(w) = words {
        out["words"] = json!(w);
    }
    Ok(out)
}

/// Pastes an API key over what is kept: a session is revoked first and the
/// answer says whether that went through (`revoked`, and words when not).
pub fn paste_key(secrets: &Secrets, target: &str, pasted: &str, revoke: &Revoke, log: &dyn Fn(&str)) -> Result<Value, (u16, String)> {
    // A key is checked before anything is revoked.
    xenonet_engine::delivery::starts::codex_key(pasted).map_err(|why| (400, why))?;
    let was = if matches!(read(secrets, target), Ok(Some(Kept::Session(_)))) { Some(forget_with_revoke(secrets, target, revoke)?) } else { None };
    let mut out = super::starts::sign_in_on(secrets, "codex", "sign-in", pasted, log)?;
    if let Some(was) = was {
        out["revoked"] = was["revoked"].clone();
        if !was["words"].is_null() {
            out["words"] = was["words"].clone();
        }
    }
    Ok(out)
}

/// `xenonet runs sign-in --app codex` and its kin, for the ChatGPT sign-in:
/// `device-start` (the link and code), `device-wait` (the outcome, or
/// pending), `forget` (revoked first), `sign-in` with a pasted key (which
/// replaces a ChatGPT sign-in, revoking it) and `status`.
pub fn codex_sign_in(w: &Runtime, action: &str, pasted: &str) -> Result<Value, (u16, String)> {
    let target = xenonet_engine::delivery::starts::sign_in_target("codex").ok_or((400, "codex has no sign-in of XenoNet's to keep".to_owned()))?;
    let lock = || {
        let path = w.starts.codex_lock_path().map_err(|why| (409, why))?;
        SessionLock::take_at(&path).ok_or_else(|| (409, BUSY.to_owned()))
    };
    match action {
        "device-start" => {
            if let Some(flow) = w.starts.device.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone() {
                if flow.running() {
                    return flow.prompt(Duration::from_secs(5)).map_err(|why| (409, why));
                }
            }
            let held = lock()?;
            let runner = crate::compose::runtime::cellruns::runner(w).map_err(|why| (409, why))?;
            let wall = crate::compose::runtime::cellruns::wall_of(w).map_err(|why| (409, why))?;
            let flow = begin(runner, wall, Arc::new(crate::compose::runtime::starts::secrets(w)), target, held, real_revoke());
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
            let _held = lock()?;
            let out = forget_with_revoke(&crate::compose::runtime::starts::secrets(w), target, &real_revoke())?;
            w.log("info", "runs.sign-in", "XenoNet forgot its Codex runs' sign-in");
            Ok(out)
        }
        "sign-in" => {
            let _held = lock()?;
            paste_key(&crate::compose::runtime::starts::secrets(w), target, pasted, &real_revoke(), &|said| w.log("info", "runs.sign-in", said))
        }
        "status" => {
            // A damaged read may be a write in the middle of its steps: wait for the lock a moment first.
            if let Ok(path) = w.starts.codex_lock_path() {
                let _ = read_settled(&crate::compose::runtime::starts::secrets(w), target, &path, Duration::from_secs(3));
            }
            super::starts::sign_in_with(w, "codex", action, pasted)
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

    /// Every target of the store that is this sign-in's, whatever generation it is.
    fn ours(s: &Secrets) -> Vec<String> {
        s.memory_targets().into_iter().filter(|t| t.starts_with(T)).collect()
    }

    fn manifest_n(s: &Secrets) -> usize {
        s.get(T).expect("get").expect("head").split(':').nth(1).and_then(|n| n.parse().ok()).expect("n")
    }

    #[test]
    fn a_session_far_over_the_stores_limit_is_kept_in_pieces_named_by_generation_and_read_back_whole() {
        let s = store();
        let json = session(6000, "refresh-one");
        let manifest = write_session(&s, T, &json, "a session").expect("kept");
        assert!(manifest.starts_with("chatgpt1:") && manifest_n(&s) >= 8, "{manifest}");
        assert_eq!(s.get(T).expect("get").as_deref(), Some(manifest.as_str()));
        let generation = manifest.rsplit(':').next().expect("hash")[..8].to_owned();
        for i in 1..=manifest_n(&s) {
            let piece = s.get(&format!("{T} {generation} {i}")).expect("get").expect("a piece");
            assert!(piece.len() <= 900 && !piece.contains(['"', '\\']), "{i}");
        }
        assert!(s.get(&format!("{T} 1")).expect("get").is_none(), "no piece is named by number alone");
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
        let piece = ours(&s).into_iter().find(|t| t.matches(' ').count() >= 3 && t.ends_with(" 2")).expect("a second piece");
        s.remove(&piece).expect("remove");
        assert!(read(&s, T).expect_err("damaged").contains("damaged"));
        let s = store();
        write_session(&s, T, &session(3000, "refresh-one"), "x").expect("kept");
        let piece = ours(&s).into_iter().find(|t| t.ends_with(" 1")).expect("a first piece");
        s.set(&piece, "AAAAAAAAAA", "x").expect("set");
        assert!(read(&s, T).is_err());
        s.set(T, "chatgpt1:0:abc", "x").expect("set");
        assert!(read(&s, T).is_err());
        s.set(T, "something-else-entirely", "x").expect("set");
        assert!(read(&s, T).is_err());
    }

    #[test]
    fn a_new_session_leaves_none_of_the_old_ones_pieces_and_forget_takes_out_all() {
        let s = store();
        write_session(&s, T, &session(6000, "a"), "x").expect("kept");
        let before = ours(&s).len();
        write_session(&s, T, &session(1500, "b"), "x").expect("kept");
        let n = manifest_n(&s);
        // The head, the index and the new generation's pieces: nothing of the first.
        assert_eq!(ours(&s).len(), n + 2, "{:?} (it was {before})", ours(&s));
        assert!(matches!(read(&s, T).expect("read"), Some(Kept::Session(k)) if k.json.contains("\"b\"")));
        // The same session again is one generation, and none of it is deleted.
        write_session(&s, T, &session(1500, "b"), "x").expect("kept");
        assert_eq!(ours(&s).len(), n + 2);
        assert!(matches!(read(&s, T).expect("read"), Some(Kept::Session(_))));
        assert!(forget(&s, T).expect("forget"));
        assert_eq!(ours(&s), Vec::<String>::new(), "nothing of it is left");
        assert!(!forget(&s, T).expect("forget"), "nothing left to forget");
    }

    #[test]
    fn a_write_that_stops_anywhere_leaves_the_old_session_whole_and_the_next_write_or_a_forget_sweeps_what_it_left() {
        let s = store();
        let old = session(3000, "old");
        write_session(&s, T, &old, "x").expect("kept");
        let whole = ours(&s).len();
        let kept_now = |s: &Secrets| match read(s, T).expect("read") {
            Some(Kept::Session(k)) => k.json,
            other => panic!("{other:?}"),
        };
        // Stopped after the new pieces and before the manifest: the old one is read, whole; the new pieces are there.
        let torn = stage_session(&s, T, &session(4000, "torn"), "x").expect("staged");
        assert_eq!(kept_now(&s), old);
        assert!(ours(&s).len() > whole, "the torn generation's pieces are in the store");
        // A forget sweeps them too, though no manifest names them.
        let again = store();
        write_session(&again, T, &old, "x").expect("kept");
        stage_session(&again, T, &session(4000, "torn"), "x").expect("staged");
        assert!(forget(&again, T).expect("forget"));
        assert_eq!(ours(&again), Vec::<String>::new());
        // The next write sweeps them: the torn generation, and the old one it replaces.
        let new = session(2000, "new");
        write_session(&s, T, &new, "x").expect("kept");
        assert_eq!(kept_now(&s), new);
        assert_eq!(ours(&s).len(), manifest_n(&s) + 2, "only the new generation, the head and the index: {:?}", ours(&s));
        // Stopped after the manifest and before the old generation was deleted: the new one is read, and the next write sweeps the old.
        let mid = store();
        write_session(&mid, T, &old, "x").expect("kept");
        let new2 = session(2000, "new2");
        let staged = stage_session(&mid, T, &new2, "x").expect("staged");
        publish_manifest(&mid, T, &staged, "x").expect("manifest");
        assert_eq!(kept_now(&mid), new2);
        assert!(ours(&mid).len() > manifest_n(&mid) + 2, "the old generation is still there");
        write_session(&mid, T, &new2, "x").expect("kept");
        assert_eq!(ours(&mid).len(), manifest_n(&mid) + 2, "{:?}", ours(&mid));
        let _ = torn;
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
