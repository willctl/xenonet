//! A compacted range in parts (docs/design/network.md, compaction): an
//! author's answer to a member far behind holds the header of every entry
//! compacted, which past a few thousand is more than one record takes. It
//! goes as several `compacted` records in a row, each with its slice of the
//! live entries and headers and, inside `body`, its number (`part`) and how
//! many there are (`of`); the receiver joins them before it reads any,
//! since the header chain only checks whole. One that fits goes as it is.

use crate::dial::PeerId;
use crate::link2::{Control, Out};
use serde_json::{json, Map, Value};
use std::collections::HashMap;
use xenonet_log::feed::Compacted;

/// About how many bytes of entries and headers one part carries: well
/// under a record's limit, with an entry's most past it.
const PART: usize = 512 << 10;
/// The most bytes of parts kept for one peer: some 200,000 headers.
const MOST: usize = 64 << 20;

/// `c` as the records that carry it, in order.
pub fn split(network: &str, author: &str, c: &Compacted) -> Vec<Out> {
    split_at(network, author, c, PART)
}

fn split_at(network: &str, author: &str, c: &Compacted, most: usize) -> Vec<Out> {
    let mut whole = c.to_json();
    let mut bodies: Vec<Map<String, Value>> = vec![Map::new()];
    let mut size = 0;
    for list in ["live", "headers"] {
        for v in whole[list].as_array_mut().map(std::mem::take).unwrap_or_default() {
            let n = v.to_string().len() + 1;
            if size > 0 && size + n > most {
                bodies.push(Map::new());
                size = 0;
            }
            size += n;
            if let Some(Value::Array(a)) = bodies.last_mut().map(|b| b.entry(list).or_insert_with(|| json!([]))) {
                a.push(v);
            }
        }
    }
    let of = bodies.len();
    let parts = bodies.into_iter().enumerate().map(|(i, mut b)| {
        for list in ["live", "headers"] {
            b.entry(list).or_insert_with(|| json!([]));
        }
        if i == 0 {
            b.insert("compact".into(), whole["compact"].take());
        }
        if of > 1 {
            b.insert("part".into(), json!(i));
            b.insert("of".into(), json!(of));
        }
        Out::Control(Control::Compacted { network: network.into(), author: author.into(), body: Value::Object(b) })
    });
    parts.collect()
}

/// The parts taken so far of the range each peer is sending: one at a
/// time, since a peer sends all of one before the next.
#[derive(Debug, Default)]
pub struct Parts {
    open: HashMap<PeerId, Open>,
}

#[derive(Debug)]
struct Open {
    feed: (String, String),
    next: u64,
    of: u64,
    size: usize,
    body: Value,
}

impl Parts {
    /// A `compacted` record from `peer`: the whole body once its last part
    /// is here, and at once for one sent whole. A part out of its turn (the
    /// first ones went on a connection that ended) is dropped with what
    /// came before it: the fetch asks again.
    pub fn take(&mut self, peer: PeerId, network: &str, author: &str, mut body: Value) -> Option<Value> {
        let (Some(part), Some(of)) = (body["part"].as_u64(), body["of"].as_u64()) else { return Some(body) };
        let size = body.to_string().len();
        if part == 0 {
            self.open.insert(peer, Open { feed: (network.into(), author.into()), next: 1, of, size, body });
        } else {
            let had = self.open.get_mut(&peer).filter(|o| o.next == part && o.of == of && o.feed.0 == network && o.feed.1 == author && o.size + size <= MOST);
            let Some(o) = had else {
                self.open.remove(&peer);
                return None;
            };
            for list in ["live", "headers"] {
                if let (Some(into), Some(more)) = (o.body[list].as_array_mut(), body[list].as_array_mut()) {
                    into.append(more);
                }
            }
            o.next += 1;
            o.size += size;
        }
        let whole = self.open.get(&peer).is_some_and(|o| o.next >= o.of);
        whole.then(|| self.open.remove(&peer).map(|o| o.body)).flatten()
    }

    /// The connection to `peer` ended: the rest of what it was sending
    /// doesn't come.
    pub fn ended(&mut self, peer: PeerId) {
        self.open.remove(&peer);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use xenonet_id::sign::{KeyHome, SeedSigner, Signer};
    use xenonet_log::feed::{FeedEntry, Kind, Writer};

    const N: &str = "net_00000000000000000000000000000001";
    const T: u64 = 1_792_512_000_000;

    fn compacted(n: u64) -> Compacted {
        let key = SeedSigner::from_seed(&[7; 32], KeyHome::File).unwrap();
        let mut w = Writer::start(key.public().id(), N, T);
        let es: Vec<FeedEntry> = (0..n).map(|i| w.write(&key, Kind::Claim, T, json!({ "project": "prj_atlas", "path": format!("{i}.rs") })).unwrap()).collect();
        let compact = w.compact(&key, T, &[1, n]).unwrap();
        Compacted { compact, live: vec![es[0].clone(), es[es.len() - 1].clone()], headers: es.iter().map(FeedEntry::header).collect() }
    }

    fn bodies(outs: &[Out]) -> Vec<Value> {
        outs.iter()
            .map(|o| match o {
                Out::Control(Control::Compacted { body, .. }) => body.clone(),
                other => panic!("{other:?}"),
            })
            .collect()
    }

    #[test]
    fn a_range_too_long_for_one_record_goes_in_parts_that_join_to_it() {
        let c = compacted(40);
        let one = bodies(&split(N, "a", &c));
        assert_eq!(one, [c.to_json()], "one that fits goes as it is");

        let parts = bodies(&split_at(N, "a", &c, 4_000));
        assert!(parts.len() > 3 && parts.iter().all(|b| b.to_string().len() < 6_000), "{}", parts.len());
        let p = PeerId([1; 32]);
        let mut got = Parts::default();
        let joined: Vec<Value> = parts.iter().filter_map(|b| got.take(p, N, "a", b.clone())).collect();
        assert_eq!(joined.len(), 1, "once, with the last");
        assert_eq!(Compacted::parse(&joined[0]).unwrap(), c);
        assert_eq!(got.take(p, N, "a", one[0].clone()), Some(one[0].clone()));
    }

    #[test]
    fn a_part_that_isnt_the_next_drops_what_came_before_it() {
        let parts = bodies(&split_at(N, "a", &compacted(40), 4_000));
        let (p, last) = (PeerId([1; 32]), parts.len() - 1);
        let mut got = Parts::default();
        assert_eq!(got.take(p, N, "a", parts[0].clone()), None);
        assert_eq!(got.take(p, N, "a", parts[2].clone()), None, "one is missing");
        assert!(got.open.is_empty());
        for b in &parts[..last] {
            assert_eq!(got.take(p, N, "a", b.clone()), None);
        }
        assert_eq!(got.take(PeerId([2; 32]), N, "a", parts[last].clone()), None, "another peer's");
        got.ended(p);
        assert_eq!(got.take(p, N, "a", parts[last].clone()), None, "the connection ended");
        for b in &parts[..last] {
            got.take(p, N, "a", b.clone());
        }
        assert!(got.take(p, N, "a", parts[last].clone()).is_some(), "sent again from the first");
    }
}
