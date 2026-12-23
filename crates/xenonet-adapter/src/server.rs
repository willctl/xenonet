//! An app's own server, which takes messages for its sessions
//! (`Ways::server`). An adapter whose app has one brings a `Server`
//! (`Platform::server`): which processes are its servers, how a port is
//! asked whether it's one, and the routes and answers are its own. The
//! commands, files, clock and HTTP it goes through are the `Machine`'s,
//! which the binary brings, or a test's fake.

use serde_json::Value;

/// How a way in went: where the message went, or why it didn't.
pub type Delivered = Result<String, String>;

/// What a server answered.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Answer {
    pub status: u16,
    pub body: Vec<u8>,
}

impl Answer {
    /// Whether it's a 2xx.
    pub fn ok(&self) -> bool {
        (200..300).contains(&self.status)
    }
}

/// The machine a server is looked for on.
pub trait Machine {
    /// The system, as Node names it (darwin, linux, win32).
    fn platform(&self) -> &str {
        xenonet_os::platform()
    }
    /// The time, in ms.
    fn now(&mut self) -> f64;
    /// A command's output, or "" when it failed.
    fn run(&mut self, cmd: &str, args: &[&str]) -> String;
    /// A file's text, or None when it can't be read.
    fn read_file(&mut self, path: &str) -> Option<String>;
    /// A folder's entries' names, or None when it can't be read.
    fn readdir(&mut self, path: &str) -> Option<Vec<String>>;
    /// Where a link points, or None when it can't be read.
    fn readlink(&mut self, path: &str) -> Option<String>;
    /// A request to a server on this machine, with `body` as JSON when it
    /// has one, within `ms`: the answer, or why there was none.
    fn fetch(&mut self, method: &str, url: &str, body: Option<&str>, ms: f64) -> Result<Answer, String>;
}

/// An app's servers, found and asked. It keeps what it found for a while,
/// so whoever routes messages holds on to one.
pub trait Server: Send + Sync {
    /// Where the servers running now answer.
    fn servers(&self, m: &mut dyn Machine) -> Vec<String>;

    /// What the app says of a session (`{ title, directory, updated, busy }`),
    /// by XenoNet's id for it; None when no running server knows it.
    fn info(&self, m: &mut dyn Machine, id: &str) -> Option<Value>;

    /// A message handed to the session's server.
    fn deliver(&self, m: &mut dyn Machine, id: &str, text: &str) -> Delivered;
}
