//! Where a refresh of the map spends its time: each phase timed as it
//! ends, the last refresh's and the slowest one's kept in the map's block
//! (/api/health), and a line in the log for one that took a second. By a
//! monotonic clock rather than the map's own, which tests stop.

use crate::runtime::blocks::{health_of, Block};
use crate::runtime::util::{items, lock, log, num, s, Clock};
use serde_json::{json, Map, Value};
use std::fmt::Write as _;
use std::sync::Mutex;
use std::time::{Duration, Instant};
use xenonet_blocks::lifecycle::Lifecycle;

/// A refresh this long is slow, and says where the time went.
const SLOW: Duration = Duration::from_secs(1);

/// One refresh's phases, in order. A phase runs from the last one's end to
/// its own, so together they are the whole refresh, with any wait for a
/// lock in the phase that waited.
pub struct Phases {
    at: Instant,
    spent: Vec<(&'static str, Duration)>,
}

impl Phases {
    pub fn start() -> Phases {
        Phases { at: Instant::now(), spent: Vec::new() }
    }

    /// The phase that ran until now is over.
    pub fn end(&mut self, phase: &'static str) {
        let now = Instant::now();
        self.spent.push((phase, now - self.at));
        self.at = now;
    }

    fn total(&self) -> Duration {
        self.spent.iter().map(|(_, d)| *d).sum()
    }
}

// Milliseconds, to a tenth.
fn ms(d: Duration) -> f64 {
    (d.as_secs_f64() * 1e4).round() / 10.0
}

/// A slow refresh's line: the phases, longest first, then how long each
/// source of the map took by its own account (the apps' lists run
/// together, so their phase is about the slowest of them).
fn line(p: &Phases, sources: &Value) -> String {
    let mut spent = p.spent.clone();
    spent.sort_by_key(|(_, d)| std::cmp::Reverse(*d));
    let mut out = format!("the map took {:.0} ms to make:", ms(p.total()));
    for (i, (phase, d)) in spent.iter().enumerate() {
        let _ = write!(out, "{} {phase} {:.0}", if i == 0 { "" } else { "," }, ms(*d));
    }
    let read: Vec<String> = items(Some(sources)).iter().filter_map(|x| Some(format!("{} {:.0}", s(x, "name")?, x.get("ms")?.as_f64()?))).collect();
    if !read.is_empty() {
        let _ = write!(out, "; its sources: {}", read.join(", "));
    }
    out
}

struct Inner {
    life: Lifecycle,
    last: Value,
    slowest: (Duration, Value),
}

/// The map's block: how its refreshes went, and where their time went.
pub struct Refreshes {
    inner: Mutex<Inner>,
    clock: Clock,
}

impl Refreshes {
    pub fn new(clock: Clock) -> Refreshes {
        Refreshes { inner: Mutex::new(Inner { life: Lifecycle::new(clock.now()), last: Value::Null, slowest: (Duration::ZERO, Value::Null) }), clock }
    }

    /// A refresh that made the map, with the map's sources.
    pub fn done(&self, p: &Phases, sources: &Value) {
        let (now, total) = (self.clock.now(), p.total());
        let phases: Map<String, Value> = p.spent.iter().map(|(phase, d)| ((*phase).to_string(), num(ms(*d)))).collect();
        let took = json!({ "at": num(now), "ms": num(ms(total)), "phases": phases });
        {
            let mut g = lock(&self.inner);
            g.life.count("refreshes", 1.0);
            g.life.ok(now);
            if total > g.slowest.0 {
                g.slowest = (total, took.clone());
            }
            g.last = took;
        }
        if total >= SLOW {
            log("info", "state.slow", &line(p, sources));
        }
    }

    /// One that didn't.
    pub fn failed(&self, why: &str) {
        let now = self.clock.now();
        lock(&self.inner).life.problem(why, now);
    }
}

impl Block for Refreshes {
    fn name(&self) -> String {
        "map".into()
    }
    fn health(&self) -> Value {
        let g = lock(&self.inner);
        let mut h = health_of("map", "refresh", &g.life, &[], Value::Null);
        h["last"] = g.last.clone();
        h["slowest"] = g.slowest.1.clone();
        h
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_last_the_slowest_and_the_line_a_slow_one_leaves() {
        let r = Refreshes::new(Clock::fixed(5.0));
        assert_eq!((r.health()["last"].clone(), r.health()["state"].as_str()), (Value::Null, Some("idle")));
        let of = |ms: &[(&'static str, u64)]| Phases { at: Instant::now(), spent: ms.iter().map(|(p, d)| (*p, Duration::from_millis(*d))).collect() };
        let slow = of(&[("sessions", 300), ("watches", 2000)]);
        r.done(&slow, &Value::Null);
        r.done(&of(&[("sessions", 20), ("watches", 1)]), &Value::Null);
        let h = r.health();
        assert_eq!(h["last"], json!({ "at": 5, "ms": 21, "phases": { "sessions": 20, "watches": 1 } }));
        assert_eq!((h["slowest"]["ms"].as_f64(), h["counters"]["refreshes"].as_f64()), (Some(2300.0), Some(2.0)));
        let sources = json!([{ "name": "codex", "ms": 290 }, { "name": "live", "ok": true }]);
        assert_eq!(line(&slow, &sources), "the map took 2300 ms to make: watches 2000, sessions 300; its sources: codex 290");
        r.failed("no");
        assert_eq!((r.health()["state"].as_str(), r.health()["lastError"]["message"].as_str()), (Some("degraded"), Some("no")));
    }
}
