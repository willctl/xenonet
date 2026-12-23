//! A listener's next connection, for every socket the service listens on.
//!
//! An accept that fails isn't the end of the listener: out of file
//! descriptors, the connection stays queued and the next accept fails the
//! same way at once. So the loop pauses after a failure instead of taking a
//! core until some are free, and never stops listening.

use std::future::Future;
use std::time::Duration;
use tokio::time::Instant;

const PAUSE: Duration = Duration::from_millis(100);
/// A failure is said at most this often.
const SAY_EVERY: Duration = Duration::from_secs(60);

pub struct Accept {
    /// What connects there, for the log: "XenoNet's API".
    what: &'static str,
    log: Box<dyn Fn(&str) + Send + Sync>,
    said_at: Option<Instant>,
}

impl Accept {
    pub fn new(what: &'static str, log: impl Fn(&str) + Send + Sync + 'static) -> Accept {
        Accept { what, log: Box::new(log), said_at: None }
    }

    /// The next connection `accept` gives, however often it fails first. A
    /// failure is said when it starts, and again once connections are taken:
    /// with no descriptor left, the first may not reach the log's file.
    pub async fn next<T, F: Future<Output = std::io::Result<T>>>(&mut self, mut accept: impl FnMut() -> F) -> T {
        let mut failing: Option<(Instant, String)> = None;
        loop {
            let e = match accept().await {
                Ok(connection) => {
                    if let Some((since, why)) = failing {
                        (self.log)(&format!("{} takes connections again, after {} s: {why}", self.what, since.elapsed().as_secs()));
                    }
                    return connection;
                }
                Err(e) => e,
            };
            if self.said_at.is_none_or(|at| at.elapsed() >= SAY_EVERY) {
                self.said_at = Some(Instant::now());
                (self.log)(&format!("{} can't take a connection: {e}", self.what));
                failing.get_or_insert_with(|| (Instant::now(), e.to_string()));
            }
            tokio::time::sleep(PAUSE).await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};
    use xenonet_os::sync::Locked;

    #[tokio::test(start_paused = true)]
    async fn a_failed_accept_waits_is_said_once_and_the_next_connection_is_taken() {
        let said = Arc::new(Mutex::new(Vec::new()));
        let s = said.clone();
        let mut accept = Accept::new("the test", move |w| s.locked().push(w.to_string()));
        let start = Instant::now();
        for round in 1..=2 {
            let mut left = 3;
            let got = accept
                .next(|| {
                    left -= 1;
                    let r = if left >= 0 { Err(std::io::Error::other("no descriptors")) } else { Ok(7) };
                    std::future::ready(r)
                })
                .await;
            assert_eq!((got, start.elapsed()), (7, PAUSE * 3 * round));
        }
        assert_eq!(*said.locked(), ["the test can't take a connection: no descriptors", "the test takes connections again, after 0 s: no descriptors"]);
    }
}
