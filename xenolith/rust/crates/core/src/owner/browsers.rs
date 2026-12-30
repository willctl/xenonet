//! Only opt-in HTTPS cookies survive a restart. The private registry holds
//! verifiers, never cookies. A separate service-only key authenticates the
//! registry and binds it to this owner, library and HTTPS origin.
use super::{digest, is_key, matches, secret};
use crate::{paths::AppPaths, text::now_ms, wiki::write_private};
use hmac::{Hmac, KeyInit, Mac};
use serde::{Deserialize, Serialize};
use std::{
    fs, io,
    path::PathBuf,
    time::{Duration, Instant},
};

const LIMIT: usize = 32;
const MAX_MS: i64 = 720 * 3_600_000;

#[derive(Clone, Serialize, Deserialize)]
struct Record {
    verifier: String,
    issued: i64,
    expires: i64,
}

#[derive(Serialize, Deserialize)]
struct Registry {
    sessions: Vec<Record>,
    tag: [u8; 32],
}

struct Store {
    path: PathBuf,
    key: String,
    scope: String,
}

impl Store {
    fn open(paths: &AppPaths, scope: String) -> io::Result<Self> {
        let dir = paths.state_dir.join("runtime");
        let file = dir.join("browser.key");
        let key = match fs::read_to_string(&file) {
            Ok(k) if is_key(&k) => k,
            Ok(_) => return Err(io::ErrorKind::InvalidData.into()),
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                let k = secret()?;
                xenonet_os::private_file::write_new(&file, k.as_bytes(), &[])?;
                k
            }
            Err(e) => return Err(e),
        };
        Ok(Self { path: dir.join("browser-sessions.json"), key, scope })
    }
    fn mac(&self, records: &[Record]) -> io::Result<Hmac<sha2_auth::Sha256>> {
        let mut mac = Hmac::<sha2_auth::Sha256>::new_from_slice(self.key.as_bytes()).map_err(io::Error::other)?;
        mac.update(b"xenolith/browser-sessions/v1/");
        mac.update(&serde_json::to_vec(&(&self.scope, records))?);
        Ok(mac)
    }
    fn read(&self) -> io::Result<Vec<Record>> {
        use io::Read;
        let file = match fs::File::open(&self.path) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(vec![]),
            other => other?,
        };
        let mut bytes = Vec::new();
        file.take(16_385).read_to_end(&mut bytes)?;
        if bytes.len() > 16_384 {
            return Err(io::ErrorKind::InvalidData.into());
        }
        let registry: Registry = serde_json::from_slice(&bytes).map_err(|_| io::ErrorKind::InvalidData)?;
        if registry.sessions.len() > LIMIT || self.mac(&registry.sessions)?.verify_slice(&registry.tag).is_err() {
            return Err(io::ErrorKind::InvalidData.into());
        }
        Ok(registry.sessions)
    }
    fn write(&self, sessions: Vec<Record>) -> io::Result<()> {
        let tag = self.mac(&sessions)?.finalize().into_bytes().into();
        write_private(&self.path, &serde_json::to_string(&Registry { sessions, tag })?, &[])
    }
}

#[derive(Clone)]
struct Session {
    record: Record,
    deadline: Instant,
    remembered: bool,
}
impl Session {
    fn active(&self, now: i64) -> bool {
        self.record.issued <= now && now < self.record.expires && Instant::now() < self.deadline
    }
}

#[derive(Default)]
pub struct Browsers {
    sessions: Vec<Session>,
    store: Option<Store>,
}

impl Browsers {
    pub fn open(paths: &AppPaths, origin: &str, owner: &str, library: &std::path::Path, hours: u64) -> io::Result<Self> {
        let store = Store::open(paths, serde_json::to_string(&(origin, owner, library))?)?;
        let now = now_ms();
        // A malformed or unauthenticated file authorizes nobody. A fresh
        // pairing can replace it. Never extend a previous deadline.
        let (records, mut changed) = match store.read() {
            Ok(records) => (records, false),
            Err(e) if e.kind() == io::ErrorKind::InvalidData => (vec![], true),
            Err(e) => return Err(e),
        };
        let mut sessions = vec![];
        for mut record in records {
            let limit = record.issued.saturating_add((hours.min(720) as i64) * 3_600_000);
            if record.expires > limit {
                record.expires = limit;
                changed = true;
            }
            if record.issued > now || record.expires <= now || !is_key(&record.verifier) {
                changed = true;
                continue;
            }
            let deadline = Instant::now() + Duration::from_millis((record.expires - now) as u64);
            sessions.push(Session { record, deadline, remembered: true });
        }
        if changed {
            store.write(sessions.iter().map(|s| s.record.clone()).collect())?;
        }
        Ok(Self { sessions, store: Some(store) })
    }
    pub fn persistent(&self) -> bool {
        self.store.is_some()
    }
    pub fn expiry(&self, key: &str, cookie: bool) -> Option<i64> {
        if !is_key(key) {
            return None;
        }
        let want = digest(key);
        let now = now_ms();
        self.sessions.iter().find(|s| s.remembered == cookie && s.active(now) && matches(&s.record.verifier, &want)).map(|s| s.record.expires)
    }
    // Serialize changes under the pairing lock. Publish in memory only
    // after durable storage succeeds, including revocation and eviction.
    fn replace(&mut self, next: Vec<Session>, save: bool) -> io::Result<()> {
        if save {
            let store = self.store.as_ref().ok_or(io::ErrorKind::NotConnected)?;
            store.write(next.iter().filter(|s| s.remembered).map(|s| s.record.clone()).collect())?;
        }
        self.sessions = next;
        Ok(())
    }
    pub fn add(&mut self, key: &str, remembered: bool, seconds: u64) -> io::Result<()> {
        if !is_key(key) || !(1..=MAX_MS as u64 / 1000).contains(&seconds) {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        let now = now_ms();
        let mut next = self.sessions.clone();
        next.retain(|s| s.active(now));
        if next.len() >= LIMIT {
            next.remove(0);
        }
        let removed = next.len() != self.sessions.len() && self.persistent();
        let record = Record { verifier: digest(key), issued: now, expires: now + seconds as i64 * 1000 };
        next.push(Session { record, deadline: Instant::now() + Duration::from_secs(seconds), remembered });
        self.replace(next, remembered || removed)
    }
    pub fn revoke(&mut self, key: &str) -> io::Result<()> {
        let want = digest(key);
        let mut next = self.sessions.clone();
        let save = next.iter().any(|s| s.remembered && matches(&s.record.verifier, &want));
        next.retain(|s| !matches(&s.record.verifier, &want));
        self.replace(next, save)
    }
    pub fn revoke_all(&mut self) -> io::Result<()> {
        self.replace(vec![], self.persistent())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;
    fn home() -> AppPaths {
        let root = std::env::temp_dir().join(format!("browser-test-{}", crate::text::random_hex(12)));
        AppPaths::from_env(&[("XENOLITH_HOME".into(), root.to_string_lossy().into_owned())].into_iter().collect())
    }
    fn open(paths: &AppPaths, hours: u64) -> Browsers {
        Browsers::open(paths, "https://library.example", "owner", Path::new("library"), hours).unwrap()
    }
    #[test]
    fn expiry_never_slides_and_a_shorter_policy_sticks() {
        let paths = home();
        let k = secret().unwrap();
        let mut browsers = open(&paths, 336);
        browsers.add(&k, true, 336 * 3600).unwrap();
        let original = browsers.expiry(&k, true).unwrap();
        assert_eq!(open(&paths, 720).expiry(&k, true), Some(original));
        let shorter = open(&paths, 1).expiry(&k, true).unwrap();
        assert_eq!(original - shorter, 335 * 3_600_000);
        assert_eq!(open(&paths, 336).expiry(&k, true), Some(shorter));
        let now = now_ms();
        let store = browsers.store.unwrap();
        for (issued, expires) in [(now - 5000, now - 1000), (now + 60_000, now + 120_000)] {
            store.write(vec![Record { verifier: digest(&k), issued, expires }]).unwrap();
            assert!(open(&paths, 336).expiry(&k, true).is_none());
            assert!(store.read().unwrap().is_empty());
        }
        fs::remove_dir_all(paths.state_dir).unwrap();
    }
    #[test]
    fn copied_or_edited_records_cannot_authorize_a_browser() {
        let paths = home();
        let k = secret().unwrap();
        let mut browsers = open(&paths, 12);
        browsers.add(&k, true, 3600).unwrap();
        let file = &browsers.store.as_ref().unwrap().path;
        let raw = fs::read_to_string(file).unwrap();
        for (site, who, dir) in [("https://other.example", "owner", "library"), ("https://library.example", "other", "library"), ("https://library.example", "owner", "other")] {
            fs::write(file, &raw).unwrap();
            let changed = Browsers::open(&paths, site, who, Path::new(dir), 12).unwrap();
            assert!(changed.expiry(&k, true).is_none());
        }
        let mut data: Registry = serde_json::from_str(&raw).unwrap();
        data.sessions[0].expires += 1000;
        fs::write(file, serde_json::to_string(&data).unwrap()).unwrap();
        assert!(open(&paths, 12).expiry(&k, true).is_none());
        fs::write(file, "{").unwrap();
        assert!(open(&paths, 12).expiry(&k, true).is_none());
        fs::remove_dir_all(paths.state_dir).unwrap();
    }
    #[test]
    fn evictions_survive_restart_and_failed_storage_never_reports_success() {
        let paths = home();
        let k = secret().unwrap();
        let mut browsers = open(&paths, 12);
        browsers.add(&k, true, 3600).unwrap();
        for _ in 0..LIMIT {
            browsers.add(&secret().unwrap(), false, 3600).unwrap();
        }
        assert!(open(&paths, 12).expiry(&k, true).is_none());
        browsers.add(&k, true, 3600).unwrap();
        let store = browsers.store.as_mut().unwrap();
        store.path = paths.state_dir.join("runtime/browser.key/not-a-file");
        let other = secret().unwrap();
        assert!(browsers.add(&other, true, 3600).is_err());
        assert!(browsers.expiry(&other, true).is_none());
        assert!(browsers.revoke(&k).is_err());
        assert!(browsers.expiry(&k, true).is_some());
        assert!(browsers.revoke_all().is_err());
        fs::remove_dir_all(paths.state_dir).unwrap();
    }
}
