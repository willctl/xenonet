//! OpenCode's adapter (docs/design/direction.md, "Adapters and
//! surfaces"): its processes, its sessions reached through its own
//! server, and the reader of its database, which the watcher watches.
use std::path::PathBuf;
use std::sync::Arc;
use xenonet_adapter::apps::{app, App};
use xenonet_adapter::check::Release;
use xenonet_adapter::delivery::Ways;
use xenonet_adapter::platform::{Command, OnPath};
use xenonet_adapter::processes::Rules;
use xenonet_adapter::reader::{ListerEnv, Native};
use xenonet_adapter::watch::{self, Cursor, SessionEvent, WatchSpec};
use xenonet_adapter::{Check, CheckRow, Platform, Slot};

pub mod reader;
pub mod server;

// OpenCode: its one binary, however it was installed. Every OpenCode reads
// the same database and can open any session.
fn program(_: &str, base: &str) -> bool {
    base == "opencode" || base == "opencode.exe"
}

const COMMAND: OnPath = OnPath("opencode");

/// The adapter.
pub struct Adapter(&'static App);

impl Adapter {
    /// The adapter, as the registry holds one.
    pub fn platform() -> Arc<dyn Platform> {
        Arc::new(Adapter(app("opencode").expect("the registry has opencode")))
    }
}

impl Platform for Adapter {
    fn app(&self) -> &App {
        self.0
    }

    fn command(&self) -> Option<Box<dyn Command>> {
        Some(Box::new(COMMAND))
    }

    /// Whether the installed one is the version the reader was checked
    /// with.
    fn checks(&self) -> Vec<Box<dyn Check>> {
        let row = CheckRow { id: "opencode.release", group: "OpenCode", title: "OpenCode is a version XenoNet's reader was checked against", slot: Slot::App };
        vec![Box::new(Release { app: "opencode", row, command: COMMAND })]
    }

    fn processes(&self) -> Option<Rules> {
        Some(Rules { program, any_process: true, ..Rules::NONE })
    }

    fn delivery(&self) -> Option<Ways> {
        Some(Ways { server: true, server_alias: Some("alias opencode='opencode --hostname 127.0.0.1'"), ..Ways::default() })
    }

    fn server(&self) -> Option<Box<dyn xenonet_adapter::server::Server>> {
        Some(Box::new(server::OpenCode::new()))
    }

    fn native(&self) -> Option<Box<dyn Native>> {
        Some(Box::new(reader::Row))
    }

    /// The database and its write-ahead log, where a write lands first.
    fn watch(&self, env: &ListerEnv<'_>) -> Vec<WatchSpec> {
        WatchSpec::file("db", reader::Row.at(&env.paths()), &["-wal"]).into_iter().collect()
    }

    fn changed(&self, paths: &[PathBuf], cursor: &mut Cursor) -> Vec<SessionEvent> {
        watch::whole_source(paths, cursor)
    }
}
