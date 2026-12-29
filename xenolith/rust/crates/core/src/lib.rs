//! Xenolith's storage and the logic every program shares: where files live, pages and their
//! frontmatter, the index, the daily log, search, the inbox, cross-process locks, the request log
//! and the secret guard, in the formats FORMAT.md documents, which every earlier release wrote
//! too, so an upgrade works on the same folder. It also holds spaces, who may use them (access),
//! the audit chain, each space's chain, the upgrade from 1.x that founds them, and the grants
//! (Biscuit tokens) decisions check.

pub mod access;
pub mod activity;
pub mod agents;
pub mod asks;
pub mod askworker;
pub mod attention;
pub mod audit;
pub mod chains;
pub mod cron;
pub mod curator;
pub mod distill;
pub mod embed;
pub mod forget;
pub mod frontmatter;
pub mod grants;
pub mod held;
pub mod inbox;
pub mod keys;
pub mod life;
pub mod lint;
pub mod lock;
pub mod models;
pub mod owner;
pub mod paths;
pub mod project_history;
pub mod readcache;
pub mod reflection;
pub mod reqlog;
pub mod safeguard;
pub mod search;
pub mod secrets;
pub mod settings;
pub mod spaces;
pub mod start;
pub mod sync;
pub mod sys;
pub mod text;
pub mod upgrade;
pub mod waker;
pub mod wiki;
pub mod xenonet;

pub use wiki::{Error, Result};

/// The version of this build (kept equal to package.json's).
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
