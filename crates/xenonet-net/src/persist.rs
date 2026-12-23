//! What a machine keeps of its networks and its person between starts:
//! each network (this machine's id in it), the roster's entries, how this
//! machine last stood in it, the services published to it, its own feed (where it writes,
//! the kept entries it wrote and how far each member acked them) and how
//! it stands with the other members' feeds, the people's chains, the
//! presence blocks taken, and the token roots' certificates. The keys stay
//! files in the network's folder (`files`).
//!
//! The network crate doesn't say where these go: the composition root
//! keeps them in the store (xenonet-service's `compose::net`, over
//! xenonet-store) through this trait, and a test, or a node
//! with nothing to keep them in, uses `Memory`.

use crate::files::NetFile;
use crate::holder::Held;
use crate::mailbox::Mail;
use crate::share::Sharing;
use crate::{roster, R};
use serde_json::Value;
use std::collections::BTreeMap;
use std::sync::Mutex;
use xenonet_log::feed::{Compacted, FeedEntry, FeedStore, Fork, Head, Kind, Link, MemoryStore, Pos};
#[cfg(test)]
use xenonet_log::feed::{Feed, Offer};
use xenonet_log::person;
use xenonet_os::sync::Locked;

/// A presence block taken: the device that signed it, its nonce, and when.
pub type Seen = (String, [u8; 16], i64);

/// A person whose chain this machine holds: their id, whether they're this
/// machine's own person, and the chain's entries from entry 0.
pub type Person = (String, bool, Vec<person::Entry>);

/// Where this machine writes its feed in a network: its incarnation, the
/// kept and loose entries written in it, the incarnation's link and the
/// last kept entry it wrote (`Writer::resume`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WriterAt {
    pub inc: u64,
    pub kept: u64,
    pub loose: u64,
    /// What the incarnation's first kept entry names.
    pub link: Link,
    /// The last kept entry written, the link until the first.
    pub head: Link,
}

pub trait Persist: Send + Sync {
    /// Every network this machine is in, the one it founded or joined
    /// first, first.
    fn networks(&self) -> R<Vec<NetFile>>;
    /// The first of `networks`, if it's in one.
    fn network(&self) -> R<Option<NetFile>> {
        Ok(self.networks()?.into_iter().next())
    }
    /// A network, made or changed.
    fn put_network(&self, n: &NetFile) -> R<()>;
    /// A network's roster: its entries from entry 0.
    fn roster(&self, network: &str) -> R<Vec<roster::Entry>>;
    /// Keeps the roster's entries not kept yet.
    fn put_roster(&self, network: &str, entries: &[roster::Entry]) -> R<()>;
    /// How the network's link last stood.
    fn link(&self, network: &str) -> R<Option<Value>>;
    fn put_link(&self, network: &str, status: &Value) -> R<()>;
    /// The services this machine published to the network, in order.
    fn services(&self, network: &str) -> R<Vec<Value>>;
    fn put_services(&self, network: &str, services: &[Value]) -> R<()>;
    /// A network left: everything kept of it goes.
    fn forget(&self, network: &str) -> R<()>;
    /// The people whose chains this machine holds.
    fn persons(&self) -> R<Vec<Person>>;
    /// Keeps a person's chain; `own` makes them this machine's own person,
    /// in place of the one before.
    fn put_person(&self, id: &str, own: bool, entries: &[person::Entry]) -> R<()>;
    /// Runs `f` with the store's turn taken before the lock `f` takes: for a
    /// lock held while something is kept, which code inside a store
    /// transaction takes too (the people's chains, the presence taken).
    /// What `f` kept goes again when it fails. A store with no transactions
    /// just runs it.
    fn in_turn(&self, f: &mut dyn FnMut() -> R<()>) -> R<()> {
        f()
    }
    /// The other people's chains go; the machine's own person stays.
    fn forget_others(&self) -> R<()>;
    fn presence_seen(&self) -> R<Vec<Seen>>;
    /// The presence blocks taken, in place of what was.
    fn put_presence_seen(&self, seen: &[Seen]) -> R<()>;
    /// The token roots' certificates, in the order they were made.
    fn token_roots(&self) -> R<Vec<Value>>;
    fn put_token_roots(&self, certificates: &[Value]) -> R<()>;

    /// Where this machine writes its feed in the network, once it has begun.
    fn feed_writer(&self, network: &str) -> R<Option<WriterAt>>;
    /// Keeps where it writes, and the kept entry it just wrote: both or
    /// neither, on disk before it returns, so an incarnation and a number
    /// are never given twice.
    fn put_feed_writer(&self, network: &str, author: &str, at: WriterAt, kept: Option<&FeedEntry>) -> R<()>;
    /// The kept entries it wrote after `after`, in order, at most `limit`.
    fn feed_out_after(&self, network: &str, after: Pos, limit: usize) -> R<Vec<FeedEntry>>;
    /// The kept entries of this machine's feed in `network` from `from` on,
    /// in order, at most `limit`: what answers a Want, and what a peer's
    /// hello says it hasn't got.
    fn range(&self, network: &str, from: Pos, limit: usize) -> R<Vec<FeedEntry>> {
        self.feed_out_after(network, Pos::new(from.inc, from.seq.saturating_sub(1)), limit)
    }
    /// The answer to a member that wants this machine's feed in `network`
    /// from after `after`, when that's below the floor its latest compact
    /// entry set: the compact entry, the live entries from there on and the
    /// headers of the range. None when nothing the member lacks was
    /// compacted. A store that keeps no compaction has none.
    fn feed_compacted(&self, _network: &str, _after: Pos) -> R<Option<Compacted>> {
        Ok(None)
    }
    /// The id of the kept entry this machine wrote at `at` in `network`,
    /// whether or not a compaction dropped the entry since. None when it
    /// wrote none there.
    fn feed_out_id(&self, _network: &str, _at: Pos) -> R<Option<String>> {
        Ok(None)
    }
    /// The kept entries this machine wrote in `network` go, headers too:
    /// what it still holds of them is written again in a new incarnation.
    fn drop_feed_out(&self, _network: &str) -> R<()> {
        Err(crate::NetError::new(501, "not-kept", "this machine doesn't keep its feed"))
    }
    /// How far `member` said it holds this machine's feed.
    fn feed_ack(&self, network: &str, member: &str) -> R<Option<Pos>>;
    /// `member` holds it up to `at`; kept only when that's further.
    fn put_feed_ack(&self, network: &str, member: &str, at: Pos) -> R<()>;
    /// Where this machine stands with each author's feed: the last kept
    /// entry it applied.
    fn feed_heads(&self, network: &str) -> R<Vec<(String, Pos)>>;
    /// The authors whose feeds a fork froze here, with the fork.
    fn frozen_feeds(&self, network: &str) -> R<Vec<(String, Fork)>>;
    /// The kept entries this machine applied of `author`'s feed in
    /// `network` from `from` on, as signed, in order, at most `limit`: what
    /// it serves as a holder (`holder`). A machine that keeps none serves
    /// none.
    fn held(&self, _network: &str, _author: &str, _from: Pos, _limit: usize) -> R<Vec<Held>> {
        Ok(Vec::new())
    }
    /// As a mailbox (`mailbox`): keeps `mail` at the end of its queue,
    /// unless one with its id is there, after letting go the `evict` oldest
    /// of the queue, both or neither. Whether it was new. A store that
    /// keeps no mail refuses, so this machine is no mailbox.
    fn put_mail(&self, _mail: &Mail, _evict: usize) -> R<bool> {
        Err(crate::NetError::new(501, "not-kept", "this machine doesn't keep mail for other members"))
    }
    /// The queue for `recipient` (its machine signing key id) in
    /// `network`, oldest first, at most `limit`.
    fn mail_for(&self, _network: &str, _recipient: &str, _limit: usize) -> R<Vec<Mail>> {
        Ok(Vec::new())
    }
    /// The sizes of what the queue holds, oldest first.
    fn mail_sizes(&self, _network: &str, _recipient: &str) -> R<Vec<u64>> {
        Ok(Vec::new())
    }
    /// The recipient took these: they go.
    fn mail_took(&self, _network: &str, _recipient: &str, _ids: &[String]) -> R<()> {
        Ok(())
    }
    /// What was kept before `before` (ms) goes: how many.
    fn prune_mail(&self, _before: u64) -> R<u64> {
        Ok(0)
    }
    /// What the person shares into a network (`share`), once they said:
    /// None until then, when the network's default holds.
    fn sharing(&self, _network: &str) -> R<Option<Sharing>> {
        Ok(None)
    }
    /// Keeps what the person shares into a network. A store that keeps
    /// nothing of it refuses, so a choice is never lost silently.
    fn put_sharing(&self, _network: &str, _sharing: &Sharing) -> R<()> {
        Err(crate::NetError::new(501, "not-kept", "this machine doesn't keep what is shared into each network yet"))
    }
    /// The relays this machine adds of its own (`nodes`), by URL: a
    /// setting of this machine, in no chain.
    fn own_relays(&self) -> R<Vec<String>> {
        Ok(Vec::new())
    }
    fn put_own_relays(&self, _urls: &[String]) -> R<()> {
        Err(crate::NetError::new(501, "not-kept", "this machine doesn't keep relays of its own"))
    }
    /// Whether this machine finds its networks' members on the LAN by
    /// mDNS, as the person answered: None until they did.
    fn lan(&self) -> R<Option<bool>> {
        Ok(None)
    }
    fn put_lan(&self, _on: bool) -> R<()> {
        Err(crate::NetError::new(501, "not-kept", "this machine doesn't keep its LAN setting"))
    }
}

/// `f` on `kept`'s turn (`Persist::in_turn`), with what it returns.
pub(crate) fn on_turn<T>(kept: &dyn Persist, f: impl FnOnce() -> R<T>) -> R<T> {
    let (mut f, mut out) = (Some(f), None);
    kept.in_turn(&mut || {
        if let Some(f) = f.take() {
            out = Some(f()?);
        }
        Ok(())
    })?;
    out.ok_or_else(|| crate::NetError::internal("the store's turn didn't come"))
}

/// Everything kept in memory, gone with it: for tests, and the doctor's
/// checks of a folder with nothing kept.
#[derive(Default)]
pub struct Memory(Mutex<Kept>);

#[derive(Default, Clone)]
struct Kept {
    networks: Vec<NetFile>,
    rosters: BTreeMap<String, Vec<roster::Entry>>,
    links: BTreeMap<String, Value>,
    services: BTreeMap<String, Vec<Value>>,
    persons: BTreeMap<String, (bool, Vec<person::Entry>)>,
    seen: Vec<Seen>,
    roots: Vec<Value>,
    writers: BTreeMap<String, WriterAt>,
    out: BTreeMap<String, Vec<FeedEntry>>,
    /// The places of `out` a compact entry dropped: their headers stay.
    dropped: std::collections::BTreeSet<(String, Pos)>,
    acks: BTreeMap<(String, String), Pos>,
    sharing: BTreeMap<String, Sharing>,
    mail: Vec<Mail>,
    own_relays: Vec<String>,
    lan: Option<bool>,
    /// The members' feeds taken here, and each entry applied of them, by
    /// network and author.
    taken: MemoryStore,
    applied: BTreeMap<(String, String), BTreeMap<Pos, FeedEntry>>,
}

#[cfg(test)]
impl Memory {
    /// All it keeps now, as a backup has it.
    pub(crate) fn copy(&self) -> Memory {
        Memory(Mutex::new(self.0.locked().clone()))
    }

    /// Has a member's feed take what `f` offers it, at `now`, and keeps the
    /// entries that applied.
    pub(crate) fn take(&self, now: u64, f: impl FnOnce(&mut Feed<&mut MemoryStore>) -> Result<Offer, std::convert::Infallible>) -> Offer {
        let mut k = self.0.locked();
        let Ok(offer) = f(&mut Feed::at(&mut k.taken, now));
        if let Offer::New(entries) = &offer {
            for e in entries.iter().filter(|e| e.class() == xenonet_log::feed::Class::Kept) {
                k.applied.entry((e.group.clone(), e.author.clone())).or_default().insert(e.pos(), e.clone());
            }
        }
        offer
    }

    /// The entries applied of `author`'s feed in `network` that are open,
    /// but its compact entries: each place, and the entry's id there.
    pub(crate) fn open_of(&self, network: &str, author: &str) -> BTreeMap<Pos, String> {
        let k = self.0.locked();
        let Ok(open) = k.taken.open_upto(author, network, Pos::new(u64::MAX, u64::MAX));
        let applied = &k.applied[&(network.to_string(), author.to_string())];
        open.into_iter().filter(|o| o.kind != Kind::Compact).map(|o| (o.at, applied[&o.at].id())).collect()
    }

    /// How many entries of `author`'s feed in `network` wait behind a gap.
    pub(crate) fn behind_a_gap(&self, network: &str, author: &str) -> usize {
        self.0.locked().taken.held_count(author, network)
    }
}

// The entries of `had` and those of `more` past them.
fn extend<E: Clone>(had: &mut Vec<E>, more: &[E]) {
    if more.len() > had.len() {
        had.extend_from_slice(&more[had.len()..]);
    }
}

impl Kept {
    fn head(&self, network: &str, author: &str) -> Head {
        let Ok(head) = self.taken.head(author, network);
        head
    }
}

impl Persist for Memory {
    fn networks(&self) -> R<Vec<NetFile>> {
        Ok(self.0.locked().networks.clone())
    }
    fn put_network(&self, n: &NetFile) -> R<()> {
        let mut k = self.0.locked();
        match k.networks.iter_mut().find(|had| had.id == n.id) {
            Some(had) => *had = n.clone(),
            None => k.networks.push(n.clone()),
        }
        Ok(())
    }
    fn roster(&self, network: &str) -> R<Vec<roster::Entry>> {
        Ok(self.0.locked().rosters.get(network).cloned().unwrap_or_default())
    }
    fn put_roster(&self, network: &str, entries: &[roster::Entry]) -> R<()> {
        extend(self.0.locked().rosters.entry(network.to_string()).or_default(), entries);
        Ok(())
    }
    fn link(&self, network: &str) -> R<Option<Value>> {
        Ok(self.0.locked().links.get(network).cloned())
    }
    fn put_link(&self, network: &str, status: &Value) -> R<()> {
        let mut k = self.0.locked();
        if k.networks.iter().any(|n| n.id == network) {
            k.links.insert(network.to_string(), status.clone());
        }
        Ok(())
    }
    fn services(&self, network: &str) -> R<Vec<Value>> {
        Ok(self.0.locked().services.get(network).cloned().unwrap_or_default())
    }
    fn put_services(&self, network: &str, services: &[Value]) -> R<()> {
        self.0.locked().services.insert(network.to_string(), services.to_vec());
        Ok(())
    }
    fn forget(&self, network: &str) -> R<()> {
        let mut k = self.0.locked();
        k.networks.retain(|n| n.id != network);
        k.rosters.remove(network);
        k.links.remove(network);
        k.services.remove(network);
        k.writers.remove(network);
        k.out.remove(network);
        k.mail.retain(|m| m.network != network);
        k.acks.retain(|(n, _), _| n != network);
        k.sharing.remove(network);
        k.applied.retain(|(n, _), _| n != network);
        Ok(())
    }
    fn persons(&self) -> R<Vec<Person>> {
        Ok(self.0.locked().persons.iter().map(|(id, (own, entries))| (id.clone(), *own, entries.clone())).collect())
    }
    fn put_person(&self, id: &str, own: bool, entries: &[person::Entry]) -> R<()> {
        let mut k = self.0.locked();
        if own {
            k.persons.retain(|other, (was_own, _)| !*was_own || other == id);
        }
        let held = k.persons.entry(id.to_string()).or_insert((own, Vec::new()));
        held.0 |= own;
        extend(&mut held.1, entries);
        Ok(())
    }
    fn forget_others(&self) -> R<()> {
        self.0.locked().persons.retain(|_, (own, _)| *own);
        Ok(())
    }
    fn presence_seen(&self) -> R<Vec<Seen>> {
        Ok(self.0.locked().seen.clone())
    }
    fn put_presence_seen(&self, seen: &[Seen]) -> R<()> {
        self.0.locked().seen = seen.to_vec();
        Ok(())
    }
    fn token_roots(&self) -> R<Vec<Value>> {
        Ok(self.0.locked().roots.clone())
    }
    fn put_token_roots(&self, certificates: &[Value]) -> R<()> {
        self.0.locked().roots = certificates.to_vec();
        Ok(())
    }
    fn feed_writer(&self, network: &str) -> R<Option<WriterAt>> {
        Ok(self.0.locked().writers.get(network).copied())
    }
    fn put_feed_writer(&self, network: &str, _author: &str, at: WriterAt, kept: Option<&FeedEntry>) -> R<()> {
        let mut k = self.0.locked();
        k.writers.insert(network.to_string(), at);
        if let Some(e) = kept {
            k.out.entry(network.to_string()).or_default().push(e.clone());
            // A compact entry drops what of its range it doesn't keep live.
            if let Some(c) = e.compact() {
                let gone: Vec<Pos> = k.out[network].iter().map(FeedEntry::pos).filter(|p| p.inc == c.inc && p.seq <= c.upto && !c.keeps(*p)).collect();
                k.dropped.extend(gone.into_iter().map(|p| (network.to_string(), p)));
            }
        }
        Ok(())
    }
    fn feed_out_after(&self, network: &str, after: Pos, limit: usize) -> R<Vec<FeedEntry>> {
        let k = self.0.locked();
        let kept = |e: &&FeedEntry| !k.dropped.contains(&(network.to_string(), e.pos()));
        Ok(k.out.get(network).map(|es| es.iter().filter(|e| e.pos() > after).filter(kept).take(limit).cloned().collect()).unwrap_or_default())
    }
    fn feed_compacted(&self, network: &str, after: Pos) -> R<Option<Compacted>> {
        let k = self.0.locked();
        let Some(es) = k.out.get(network) else { return Ok(None) };
        let dropped = |e: &FeedEntry| k.dropped.contains(&(network.to_string(), e.pos()));
        let Some(compact) = es.iter().rev().find(|e| e.kind == Kind::Compact && !dropped(e)) else { return Ok(None) };
        let Some(body) = compact.compact() else { return Ok(None) };
        if after.inc > body.inc || after >= Pos::new(body.inc, body.upto) {
            return Ok(None);
        }
        let lo = if after.inc == body.inc { after.seq + 1 } else { 1 };
        let range: Vec<&FeedEntry> = es.iter().filter(|e| e.inc == body.inc && (lo..=body.upto).contains(&e.seq)).collect();
        let headers = range.iter().map(|e| e.header()).collect();
        let live = range.iter().filter(|e| !dropped(e)).map(|e| (*e).clone()).collect();
        Ok(Some(Compacted { compact: compact.clone(), live, headers }))
    }
    fn feed_out_id(&self, network: &str, at: Pos) -> R<Option<String>> {
        Ok(self.0.locked().out.get(network).and_then(|es| es.iter().find(|e| e.pos() == at).map(FeedEntry::id)))
    }
    fn drop_feed_out(&self, network: &str) -> R<()> {
        let mut k = self.0.locked();
        k.out.remove(network);
        k.dropped.retain(|(n, _)| n != network);
        Ok(())
    }
    fn feed_ack(&self, network: &str, member: &str) -> R<Option<Pos>> {
        Ok(self.0.locked().acks.get(&(network.to_string(), member.to_string())).copied())
    }
    fn put_feed_ack(&self, network: &str, member: &str, at: Pos) -> R<()> {
        let mut k = self.0.locked();
        let had = k.acks.entry((network.to_string(), member.to_string())).or_insert(at);
        *had = (*had).max(at);
        Ok(())
    }
    fn feed_heads(&self, network: &str) -> R<Vec<(String, Pos)>> {
        let k = self.0.locked();
        Ok(k.applied.keys().filter(|(n, _)| n == network).map(|(_, a)| (a.clone(), k.head(network, a).latest)).collect())
    }
    fn frozen_feeds(&self, network: &str) -> R<Vec<(String, Fork)>> {
        let k = self.0.locked();
        Ok(k.applied.keys().filter(|(n, _)| n == network).filter_map(|(_, a)| Some((a.clone(), k.head(network, a).frozen?))).collect())
    }
    fn held(&self, network: &str, author: &str, from: Pos, limit: usize) -> R<Vec<Held>> {
        let k = self.0.locked();
        let Ok(open) = k.taken.open_upto(author, network, Pos::new(u64::MAX, u64::MAX));
        let open: std::collections::BTreeSet<Pos> = open.into_iter().map(|o| o.at).collect();
        let mut out: Vec<Held> = Vec::new();
        for (at, e) in k.applied.get(&(network.to_string(), author.to_string())).into_iter().flat_map(|es| es.range(from..)).take(limit) {
            // A place only a header chain filled has no entry to serve, and
            // ends the run, as in the store.
            let before = out.last().map_or(from, |h| Pos::new(h.entry.inc, h.entry.seq + 1));
            let next = if at.inc == before.inc { before.seq.max(1) } else { 1 };
            if at.seq != next {
                break;
            }
            out.push(Held { entry: e.clone(), open: open.contains(at) });
        }
        Ok(out)
    }
    fn sharing(&self, network: &str) -> R<Option<Sharing>> {
        Ok(self.0.locked().sharing.get(network).cloned())
    }
    fn put_sharing(&self, network: &str, sharing: &Sharing) -> R<()> {
        self.0.locked().sharing.insert(network.to_string(), sharing.clone());
        Ok(())
    }
    fn own_relays(&self) -> R<Vec<String>> {
        Ok(self.0.locked().own_relays.clone())
    }
    fn lan(&self) -> R<Option<bool>> {
        Ok(self.0.locked().lan)
    }
    fn put_lan(&self, on: bool) -> R<()> {
        self.0.locked().lan = Some(on);
        Ok(())
    }
    fn put_own_relays(&self, urls: &[String]) -> R<()> {
        self.0.locked().own_relays = urls.to_vec();
        Ok(())
    }
    fn put_mail(&self, mail: &Mail, evict: usize) -> R<bool> {
        let mut k = self.0.locked();
        let same = |m: &Mail| m.network == mail.network && m.recipient == mail.recipient;
        if k.mail.iter().any(|m| same(m) && m.id == mail.id) {
            return Ok(false);
        }
        let mut gone = 0;
        k.mail.retain(|m| {
            let go = gone < evict && same(m);
            gone += usize::from(go);
            !go
        });
        k.mail.push(mail.clone());
        Ok(true)
    }
    fn mail_for(&self, network: &str, recipient: &str, limit: usize) -> R<Vec<Mail>> {
        Ok(self.0.locked().mail.iter().filter(|m| m.network == network && m.recipient == recipient).take(limit).cloned().collect())
    }
    fn mail_sizes(&self, network: &str, recipient: &str) -> R<Vec<u64>> {
        Ok(self.0.locked().mail.iter().filter(|m| m.network == network && m.recipient == recipient).map(Mail::size).collect())
    }
    fn mail_took(&self, network: &str, recipient: &str, ids: &[String]) -> R<()> {
        self.0.locked().mail.retain(|m| !(m.network == network && m.recipient == recipient && ids.contains(&m.id)));
        Ok(())
    }
    fn prune_mail(&self, before: u64) -> R<u64> {
        let mut k = self.0.locked();
        let had = k.mail.len();
        k.mail.retain(|m| m.kept >= before);
        Ok((had - k.mail.len()) as u64)
    }
}
