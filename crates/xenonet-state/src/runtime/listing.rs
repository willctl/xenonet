//! An app's listing of its sessions, asked with a deadline, so a slow app
//! (a Codex whose server hangs, a disk that stalls) doesn't hold every
//! other app's sessions off the map. One that is past it goes on by
//! itself, never two at a time: until it ends, the source is failed, which
//! keeps the sessions the map had, and its answer is the next refresh's.

use crate::runtime::util::{lock, why_ended};
use serde_json::Value;
use std::sync::{Arc, Mutex};
use std::time::Duration;

type Found = Result<Vec<Value>, String>;

/// The call that was past its deadline, if one was. `missed` says a refresh
/// came while it ran, so what that one was for may not be in its answer.
#[derive(Default)]
enum Late {
    #[default]
    No,
    Going {
        missed: bool,
    },
    Ended {
        found: Found,
        missed: bool,
    },
}

#[derive(Default)]
struct At {
    late: Late,
    /// How often what is listed changed (`moved`): an answer asked for
    /// before the last time is of what's no longer read.
    moves: u64,
}

#[derive(Default)]
pub struct Listing {
    at: Arc<Mutex<At>>,
}

impl Listing {
    /// The sessions `list` finds, off the runtime's threads, or why there
    /// are none by `within`. `again` asks for another refresh: once a late
    /// answer is there to take, and after one that may be out of date.
    pub async fn ask(&self, within: Duration, list: impl FnOnce() -> Found + Send + 'static, again: impl Fn() + Send + 'static) -> Found {
        let late = || Err(format!("its sessions took more than {within:?} to list, so the map keeps the ones it had until they come"));
        let moves = {
            let mut g = lock(&self.at);
            match std::mem::take(&mut g.late) {
                Late::No => {}
                Late::Going { .. } => {
                    g.late = Late::Going { missed: true };
                    return late();
                }
                Late::Ended { found, missed } => {
                    if missed && found.is_ok() {
                        again();
                    }
                    return found;
                }
            }
            g.moves
        };
        let mut call = tokio::task::spawn_blocking(list);
        if let Ok(found) = tokio::time::timeout(within, &mut call).await {
            return found.unwrap_or_else(|e| Err(why_ended(e)));
        }
        lock(&self.at).late = Late::Going { missed: false };
        let at = self.at.clone();
        tokio::spawn(async move {
            let found = call.await.unwrap_or_else(|e| Err(why_ended(e)));
            {
                let mut g = lock(&at);
                let missed = matches!(g.late, Late::Going { missed: true });
                // What's listed changed since it was asked: whatever it
                // found, or why it failed, the next refresh lists afresh.
                g.late = if g.moves == moves { Late::Ended { found, missed } } else { Late::No };
            }
            again();
        });
        late()
    }

    /// What is listed changed (she named a folder of the app, or took one
    /// away), and the listers with it: no answer asked for before now is
    /// taken after it.
    pub fn moved(&self) {
        let mut g = lock(&self.at);
        g.moves += 1;
        if matches!(g.late, Late::Ended { .. }) {
            g.late = Late::No;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::mpsc;

    const SOON: Duration = Duration::from_millis(50);

    #[tokio::test(flavor = "multi_thread")]
    async fn a_late_listing_goes_on_alone_and_its_answer_is_the_next_ones() {
        let l = Listing::default();
        let (asked, agains) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
        let ask = |wait: Option<mpsc::Receiver<()>>, within: Duration| {
            let (asked, agains) = (asked.clone(), agains.clone());
            l.ask(
                within,
                move || {
                    let n = asked.fetch_add(1, Ordering::SeqCst);
                    if let Some(rx) = wait {
                        let _ = rx.recv();
                    }
                    Ok(vec![json!(n)])
                },
                move || {
                    agains.fetch_add(1, Ordering::SeqCst);
                },
            )
        };
        let long = Duration::from_secs(30);
        assert_eq!(ask(None, long).await, Ok(vec![json!(0)]));
        let (go, held) = mpsc::channel();
        let why = ask(Some(held), SOON).await.expect_err("past its deadline");
        assert!(why.contains("more than 50ms"), "{why}");
        // Asked while it goes on: an answer at once, and no second call.
        assert_eq!(ask(None, long).await, Err("its sessions took more than 30s to list, so the map keeps the ones it had until they come".into()));
        assert_eq!((asked.load(Ordering::SeqCst), agains.load(Ordering::SeqCst)), (2, 0));
        go.send(()).expect("it still waits");
        while agains.load(Ordering::SeqCst) == 0 {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        // Its answer is taken, and since one was asked while it ran, one
        // more refresh is asked for, which lists again.
        assert_eq!(ask(None, long).await, Ok(vec![json!(1)]));
        assert_eq!((asked.load(Ordering::SeqCst), agains.load(Ordering::SeqCst)), (2, 2));
        assert_eq!(ask(None, long).await, Ok(vec![json!(2)]));
        assert_eq!(agains.load(Ordering::SeqCst), 2);
    }

    // One late list from before the folders changed, that ended already or
    // is still going, found something or failed: none of it is taken, and
    // the next refresh lists again.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_late_answer_from_before_the_folders_changed_is_never_taken() {
        let long = Duration::from_secs(30);
        for (found, ended_first) in [(Ok(vec![json!("old")]), true), (Ok(vec![json!("old")]), false), (Err("no answer".to_string()), false)] {
            let l = Listing::default();
            let agains = Arc::new(AtomicUsize::new(0));
            let (go, held) = mpsc::channel::<()>();
            let (n, answer) = (agains.clone(), found.clone());
            let list = move || {
                let _ = held.recv();
                answer
            };
            l.ask(SOON, list, move || {
                n.fetch_add(1, Ordering::SeqCst);
            })
            .await
            .expect_err("past its deadline");
            let ends = || async {
                go.send(()).expect("it still waits");
                while agains.load(Ordering::SeqCst) == 0 {
                    tokio::time::sleep(Duration::from_millis(5)).await;
                }
            };
            if ended_first {
                ends().await;
                l.moved();
            } else {
                l.moved();
                ends().await;
            }
            assert_eq!(l.ask(long, || Ok(vec![json!("new")]), || {}).await, Ok(vec![json!("new")]), "{found:?}, ended first: {ended_first}");
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_listing_that_panics_fails_its_own_source() {
        let l = Listing::default();
        assert_eq!(l.ask(Duration::from_secs(30), || panic!("a bad row"), || {}).await, Err("it panicked: a bad row".into()));
        assert_eq!(l.ask(Duration::from_secs(30), || Ok(vec![]), || {}).await, Ok(vec![]));
    }
}
