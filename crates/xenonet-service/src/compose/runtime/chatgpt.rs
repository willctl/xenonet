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
use base64::Engine as _;
use sha2::{Digest, Sha256};
use std::fmt::Write as _;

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
