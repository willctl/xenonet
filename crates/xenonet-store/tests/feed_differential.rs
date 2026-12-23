//! The store's side of the feeds against the one in memory. `MemoryStore`
//! is the plain reading of what a `FeedStore` promises, and `Feeds` is the
//! one machines run on, in SQL. The same random entries go through both:
//! in order, twice, out of order, with gaps, over a compaction, from an
//! author restored from a backup, and from one that forked. Each must
//! answer the same to every offer and hold the same after it, also when
//! the transaction an offer was in is undone and the offer comes again.

#![expect(clippy::unwrap_used, clippy::panic, reason = "a test fails where its helpers do")]

use serde_json::json;
use std::collections::BTreeMap;
use xenonet_id::sign::{KeyHome, SeedSigner, Signer};
use xenonet_log::feed::{live_set, Applied, Compacted, Feed, FeedEntry, FeedStore, Head, Header, Kind, Link, MemoryStore, Offer, Open, Pos, Verified, VerifiedCompacted, Writer};
use xenonet_store::sql::SqlError;
use xenonet_store::{Db, StoreError};

const NETS: [&str; 2] = ["net_00112233445566778899aabbccddeeff", "net_ffeeddccbbaa99887766554433221100"];
const T: u64 = 1_792_512_000_000;
const HOUR: u64 = 60 * 60 * 1000;
/// Past every place in a feed, as far as the store counts.
const END: Pos = Pos { inc: i64::MAX as u64, seq: i64::MAX as u64 };

struct Rng(u64);

impl Rng {
    fn below(&mut self, n: usize) -> usize {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        (self.0.wrapping_mul(0x2545_f491_4f6c_dd1d) >> 32) as usize % n
    }
}

/// What an author's store has of its feed.
#[derive(Clone)]
struct Kept {
    w: Writer,
    /// The kept entries it can send again, and the header of every one.
    held: Vec<FeedEntry>,
    headers: Vec<Header>,
}

/// One author's feed in one network.
struct Author {
    k: SeedSigner,
    now: Kept,
    backup: Kept,
    /// Everything it ever signed, which can still arrive.
    signed: Vec<FeedEntry>,
}

impl Author {
    fn new(key: u8, net: &str) -> Author {
        let k = SeedSigner::from_seed(&[key; 32], KeyHome::File).unwrap();
        // Every feed starts at one time, so their places are the same and
        // only the author and the network tell their rows apart.
        let now = Kept { w: Writer::start(k.public().id(), net, T), held: Vec::new(), headers: Vec::new() };
        Author { k, backup: now.clone(), now, signed: Vec::new() }
    }

    fn write(&mut self, kind: Kind, at: u64, body: serde_json::Value) {
        let e = self.now.w.write(&self.k, kind, at, body).unwrap();
        self.keep(e);
    }

    fn keep(&mut self, e: FeedEntry) {
        if e.prev.is_some() {
            self.now.held.push(e.clone());
            self.now.headers.push(e.header());
        }
        self.signed.push(e);
    }

    fn compact(&mut self, at: u64, rng: &mut Rng) {
        let open: Vec<bool> = (0..8).map(|_| rng.below(3) > 0).collect();
        // Nothing is written in this incarnation, or something of an
        // earlier one is still open.
        let Ok(live) = live_set(&self.now.held, self.now.w.inc(), at, |e| open[e.seq as usize % 8]) else { return };
        let Ok(e) = self.now.w.compact(&self.k, at, &live) else { return };
        self.now.held.retain(|x| x.inc == e.inc && live.contains(&x.seq));
        self.keep(e);
    }

    /// Back to the backup, in a new incarnation: one that names the last
    /// entry the backup has, or one that names none and writes what the
    /// backup held again.
    fn restore(&mut self, at: u64, again: bool, rng: &mut Rng) {
        let (last, held) = (self.now.w.inc(), std::mem::take(&mut self.backup.held));
        self.now = self.backup.clone();
        let link = if again { Link::ORIGIN } else { self.now.w.head() };
        self.now.w = Writer::restore(self.k.public().id(), self.now.w.next(Kind::Claim, at, json!({})).group, link, last, at);
        if again {
            self.now.headers.clear();
            for e in held.into_iter().filter(|e| e.kind != Kind::Compact) {
                self.write(e.kind, e.at, e.body);
            }
            self.compact(at, rng);
        } else {
            self.now.held = held;
        }
        self.backup = self.now.clone();
    }

    /// A second entry at a place it may have written already: what a
    /// restored machine does that doesn't know it was restored.
    fn fork(&mut self, at: u64) {
        let e = self.backup.w.clone().write(&self.k, Kind::Claim, at, json!({"path": "forked"})).unwrap();
        self.signed.push(e);
    }

    /// The answer to a receiver that stands at `after`, below the latest
    /// compact entry, now and then without one of its headers or entries.
    fn answer(&self, after: Pos, rng: &mut Rng) -> Option<Compacted> {
        let compact = self.now.held.iter().rev().find(|e| e.kind == Kind::Compact)?.clone();
        let c = compact.compact()?;
        if after.inc > c.inc || after >= Pos::new(c.inc, c.upto) {
            return None;
        }
        let lo = if after.inc == c.inc { after.seq + 1 } else { 1 };
        let range = |at: Pos| at.inc == c.inc && (lo..=c.upto).contains(&at.seq);
        let mut live: Vec<FeedEntry> = self.now.held.iter().filter(|e| range(e.pos())).cloned().collect();
        let mut headers: Vec<Header> = self.now.headers.iter().filter(|h| range(h.pos())).cloned().collect();
        match rng.below(8) {
            0 if !live.is_empty() => drop(live.remove(rng.below(live.len()))),
            1 if !headers.is_empty() => drop(headers.remove(rng.below(headers.len()))),
            _ => {}
        }
        Some(Compacted { compact, live, headers })
    }
}

/// What a receiver is given.
#[derive(Clone)]
enum Step {
    Offer(Verified),
    Answer(VerifiedCompacted),
    /// The person keeps the entry the receiver had.
    Unfreeze(String, &'static str),
}

#[derive(Debug, PartialEq)]
enum Took {
    Offer(Offer),
    Released(Applied),
}

fn take<S: FeedStore>(store: &mut S, now: u64, step: Step) -> Result<Took, S::Error> {
    let mut feed = Feed::at(store, now);
    Ok(match step {
        Step::Offer(e) => Took::Offer(feed.offer(e)?),
        Step::Answer(c) => Took::Offer(feed.offer_compacted(c)?),
        Step::Unfreeze(author, net) => Took::Released(feed.unfreeze(&author, net)?),
    })
}

/// All a store has of one feed, by what its author ever signed.
#[derive(Debug, PartialEq)]
struct Stands {
    head: Head,
    open: Vec<Open>,
    held: Vec<FeedEntry>,
    /// Of those, the ones up to the second place after where it stands.
    near: Vec<FeedEntry>,
    /// The first entries held of incarnations past where it stands.
    firsts: Vec<FeedEntry>,
    applied: BTreeMap<Pos, [u8; 32]>,
    loose: Vec<Pos>,
}

fn stands<S: FeedStore>(store: &S, a: &Author, net: &str) -> Result<Stands, S::Error> {
    let id = a.k.public().id();
    let head = store.head(&id, net)?;
    let mut s = Stands {
        head,
        open: store.open_upto(&id, net, END)?,
        held: Vec::new(),
        near: store.held_in(&id, net, head.latest.inc, head.latest.seq + 2)?,
        firsts: store.held_firsts(&id, net, head.latest.inc)?,
        applied: BTreeMap::new(),
        loose: Vec::new(),
    };
    let mut incs: Vec<u64> = a.signed.iter().map(|e| e.inc).collect();
    incs.sort_unstable();
    incs.dedup();
    for inc in incs {
        s.held.extend(store.held_in(&id, net, inc, END.seq)?);
    }
    for e in &a.signed {
        if e.prev.is_none() {
            if store.has_loose(&id, net, &e.hash())? {
                s.loose.push(e.pos());
            }
        } else if let Some(h) = store.kept(&id, net, e.pos())? {
            s.applied.insert(e.pos(), h);
        }
    }
    Ok(s)
}

/// Why a transaction was undone.
enum Undone {
    /// The test asked, after the store took this.
    AsAsked(Took),
    Failed(String),
}

impl From<StoreError> for Undone {
    fn from(e: StoreError) -> Undone {
        Undone::Failed(e.message)
    }
}

impl From<SqlError> for Undone {
    fn from(e: SqlError) -> Undone {
        Undone::Failed(e.to_string())
    }
}

/// What the runs came to, so that they can't pass by missing something.
#[derive(Debug, Default)]
struct Reached(BTreeMap<&'static str, usize>);

impl Reached {
    fn note(&mut self, took: &Took) {
        let what = match took {
            Took::Offer(Offer::New(a)) if a.iter().any(|e| e.kind == Kind::Compact) => "compacted",
            Took::Offer(Offer::New(a)) if a.len() > 1 => "released",
            Took::Offer(Offer::New(_)) => "applied",
            Took::Offer(Offer::Duplicate) => "duplicate",
            Took::Offer(Offer::Gap(_)) => "gap",
            Took::Offer(Offer::Fork(_)) => "fork",
            Took::Offer(Offer::Frozen(_)) => "frozen",
            Took::Offer(Offer::Stale) => "stale",
            Took::Offer(Offer::Expired) => "expired",
            Took::Released(_) => "unfrozen",
        };
        *self.0.entry(what).or_default() += 1;
    }
}

fn run(seed: u64, reached: &mut Reached) {
    let mut rng = Rng(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15));
    let mut authors: Vec<(Author, &'static str)> = [1u8, 2].iter().flat_map(|k| NETS.map(|n| (Author::new(*k, n), n))).collect();
    let (mut memory, db) = (MemoryStore::new(), Db::memory().unwrap());
    let mut now = T + HOUR;
    for step in 0..120 {
        now += 1000;
        let (a, net) = &mut authors[rng.below(4)];
        let net: &'static str = net;
        let id = a.k.public().id();
        let head = memory.head(&id, net).unwrap();
        let next = a.signed.iter().position(|e| match e.prev {
            Some(_) => e.pos() > head.latest,
            None => !memory.has_loose(&id, net, &e.hash()).unwrap(),
        });
        let next = next.unwrap_or(a.signed.len());
        let given = match rng.below(32) {
            0..=4 => {
                let (kind, body) = match rng.below(4) {
                    0 => (Kind::Intent, json!({"intent": "i", "until": now + rng.below(48) as u64 * HOUR})),
                    1 => (Kind::Report, json!({"n": step})),
                    _ => (Kind::Claim, json!({"path": step})),
                };
                a.write(kind, now, body);
                continue;
            }
            5 | 6 => {
                a.write(Kind::Message, now, json!({"text": step}));
                continue;
            }
            7 | 8 => {
                a.compact(now, &mut rng);
                continue;
            }
            9 => {
                a.backup = a.now.clone();
                // Restored with nothing lost: the new incarnation goes on
                // from an entry the receiver may not have yet.
                if rng.below(2) == 0 {
                    a.restore(now, false, &mut rng);
                }
                continue;
            }
            10 => {
                match rng.below(4) {
                    0 => a.fork(now),
                    1 => a.restore(now, false, &mut rng),
                    2 => a.restore(now, true, &mut rng),
                    // Days on, a loose entry is refused, then forgotten.
                    _ => now += rng.below(6) as u64 * 24 * HOUR,
                }
                continue;
            }
            11..=14 => match a.answer(head.latest, &mut rng) {
                Some(c) => Step::Answer(c.verify(&a.k.public()).unwrap()),
                None => continue,
            },
            15 if head.frozen.is_some() => Step::Unfreeze(id.clone(), net),
            n => {
                // The next one mostly, or a few on, or any it ever signed.
                let at = match n {
                    15..=24 => next,
                    25..=28 => next + rng.below(4),
                    _ => rng.below(a.signed.len().max(1)),
                };
                let Some(e) = a.signed.get(at) else { continue };
                Step::Offer(e.clone().verify(&a.k.public()).unwrap())
            }
        };
        let says = |why: &str| format!("seed {seed}, step {step}: {why}");
        let undone = (rng.below(4) == 0).then(|| {
            let r = db.transaction(|| -> Result<(), Undone> { Err(Undone::AsAsked(take(&mut db.feeds(), now, given.clone())?)) });
            match r {
                Err(Undone::AsAsked(took)) => took,
                Err(Undone::Failed(e)) => panic!("{}", says(&format!("the store failed: {e}"))),
                Ok(()) => unreachable!(),
            }
        });
        if undone.is_some() {
            same(&memory, &db, &authors, &says("after an offer was undone"));
        }
        let took = take(&mut memory, now, given.clone()).unwrap();
        let stored = db.transaction(|| Ok::<_, Undone>(take(&mut db.feeds(), now, given)?)).unwrap_or_else(|e| match e {
            Undone::Failed(e) => panic!("{}", says(&format!("the store failed: {e}"))),
            Undone::AsAsked(_) => unreachable!(),
        });
        assert_eq!(took, stored, "{}", says("the offer"));
        if let Some(undone) = undone {
            assert_eq!(undone, stored, "{}", says("the offer that came again"));
        }
        reached.note(&took);
        same(&memory, &db, &authors, &says("after the offer"));
    }
}

/// Both stores stand at the same place in every feed.
fn same(memory: &MemoryStore, db: &Db, authors: &[(Author, &'static str)], when: &str) {
    for (a, net) in authors {
        let (m, d) = (stands(memory, a, net).unwrap(), stands(&db.feeds(), a, net).unwrap());
        assert_eq!(m, d, "{when}");
        // `held_in` could miss some in both; the counts don't.
        assert_eq!(m.held.len(), memory.held_count(&a.k.public().id(), net), "{when}");
    }
    for net in NETS {
        let held: usize = authors.iter().filter(|(_, n)| *n == net).map(|(a, _)| memory.held_count(&a.k.public().id(), net)).sum();
        assert_eq!(db.feed_held_count(net).unwrap(), held as u64, "{when}");
    }
}

#[test]
fn the_store_takes_every_feed_as_the_one_in_memory_does() {
    let mut reached = Reached::default();
    for seed in 1..=300 {
        run(seed, &mut reached);
    }
    for what in ["compacted", "released", "applied", "duplicate", "gap", "fork", "frozen", "stale", "expired", "unfrozen"] {
        assert!(reached.0.contains_key(what), "no run came to {what}: {reached:?}");
    }
}
