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
pub struct Listing {
    late: Arc<Mutex<Late>>,
}

impl Listing {
    /// The sessions `list` finds, off the runtime's threads, or why there
    /// are none by `within`. `again` asks for another refresh: once a late
    /// answer is there to take, and after one that may be out of date.
    pub async fn ask(&self, within: Duration, list: impl FnOnce() -> Found + Send + 'static, again: impl Fn() + Send + 'static) -> Found {
        let late = || Err(format!("its sessions took more than {within:?} to list, so the map keeps the ones it had until they come"));
        {
            let mut g = lock(&self.late);
            match std::mem::take(&mut *g) {
                Late::No => {}
                Late::Going { .. } => {
                    *g = Late::Going { missed: true };
                    return late();
                }
                Late::Ended { found, missed } => {
                    if missed && found.is_ok() {
                        again();
                    }
                    return found;
                }
            }
        }
        let mut call = tokio::task::spawn_blocking(list);
        if let Ok(found) = tokio::time::timeout(within, &mut call).await {
            return found.unwrap_or_else(|e| Err(why_ended(e)));
        }
        *lock(&self.late) = Late::Going { missed: false };
        let at = self.late.clone();
        tokio::spawn(async move {
            let found = call.await.unwrap_or_else(|e| Err(why_ended(e)));
            {
                let mut g = lock(&at);
                let missed = matches!(*g, Late::Going { missed: true });
                *g = Late::Ended { found, missed };
            }
            again();
        });
        late()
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

    #[tokio::test(flavor = "multi_thread")]
    async fn a_listing_that_panics_fails_its_own_source() {
        let l = Listing::default();
        assert_eq!(l.ask(Duration::from_secs(30), || panic!("a bad row"), || {}).await, Err("it panicked: a bad row".into()));
        assert_eq!(l.ask(Duration::from_secs(30), || Ok(vec![]), || {}).await, Ok(vec![]));
    }
}
