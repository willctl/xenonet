//! Copilot CLI's adapter (docs/design/direction.md, "Adapters and
//! surfaces"): the reader of its session logs, which the watcher
//! watches.
use std::path::PathBuf;
use std::sync::Arc;
use xenonet_adapter::apps::{app, App};
use xenonet_adapter::check::Release;
use xenonet_adapter::platform::{Command, OnPath};
use xenonet_adapter::reader::{ListerEnv, Native};
use xenonet_adapter::watch::{self, Cursor, SessionEvent, WatchSpec};
use xenonet_adapter::{Check, CheckRow, Platform, Slot};

pub mod reader;

const COMMAND: OnPath = OnPath("copilot");

/// The adapter.
pub struct Adapter(&'static App);

impl Adapter {
    /// The adapter, as the registry holds one.
    pub fn platform() -> Arc<dyn Platform> {
        Arc::new(Adapter(app("copilot").expect("the registry has copilot")))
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
        let row = CheckRow { id: "copilot.release", group: "GitHub Copilot CLI", title: "GitHub Copilot CLI is a version XenoNet's reader was checked against", slot: Slot::App };
        vec![Box::new(Release { app: "copilot", row, command: COMMAND })]
    }

    fn native(&self) -> Option<Box<dyn Native>> {
        Some(Box::new(reader::Row))
    }

    /// Each session's event log, `<id>/events.jsonl` (`<id>.jsonl` before
    /// 1.0.11), and the file that has its name.
    fn watch(&self, env: &ListerEnv<'_>) -> Vec<WatchSpec> {
        vec![WatchSpec::tree("sessions", reader::Row.at(&env.paths()), &["*/events.jsonl", "*/workspace.yaml", "*.jsonl"])]
    }

    fn changed(&self, paths: &[PathBuf], cursor: &mut Cursor) -> Vec<SessionEvent> {
        let mut out = Vec::new();
        for p in paths {
            let Some(rel) = cursor.spec_of(p).and_then(|s| s.relative(p)) else { continue };
            let id = ["/events.jsonl", "/workspace.yaml", ".jsonl"].iter().find_map(|end| rel.strip_suffix(end)).map(str::to_string);
            watch::changed(p, id, &mut out);
        }
        out
    }
}
