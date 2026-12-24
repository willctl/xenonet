//! How much of an account's plan is used, which only the app's vendor
//! knows. An adapter whose vendor can be asked brings a `PlanUsage`
//! (`Platform::plan_usage`): where to ask, with which sign-in, and what an
//! answer means are its own. When to ask, and which reading wins, is the
//! map's.
//!
//! Readings are JSON, as the map keeps and shows them:
//!
//! - `{ usage: { fiveHour, sevenDay, resets: { fiveHour, sevenDay },
//!   observedAt, source } }`, the windows' shares used in percent and when
//!   each resets, null where the vendor doesn't say; or
//! - `{ reason, retryAfterMs? }`: why there's no reading, as one line for
//!   the person, and how long the vendor asked to be left alone.

use crate::reader::VendorCheck;
use async_trait::async_trait;
use serde_json::Value;

#[async_trait]
pub trait PlanUsage: Send + Sync {
    /// Asked at most this often, in ms; a reading this old says nothing
    /// about the windows now.
    fn every_ms(&self) -> f64;

    /// One reading, for the account the app is signed in to: by default,
    /// or in `folder`, a root of the app's the person named, whose sign-in
    /// is read there and nowhere else. The sign-in is read for each
    /// request, and never kept, refreshed or logged.
    async fn ask(&self, vendor: &dyn VendorCheck, folder: Option<&str>, now: f64) -> Value;

    /// The readings the vendor's desktop app keeps of its own under its
    /// data folder `dir`, oldest first (`[{ ts, fiveHour, sevenDay, resets,
    /// source }]`): null for none, Err for a file that can't be read, so
    /// the samples there were are kept.
    fn samples(&self, _vendor: &dyn VendorCheck, _dir: &str) -> Result<Value, String> {
        Ok(Value::Null)
    }
}
