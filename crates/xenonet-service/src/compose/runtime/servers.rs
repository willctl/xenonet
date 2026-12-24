//! The apps' own servers that take messages for their sessions
//! (`xenonet_adapter::server`): one of each, and the machine they're looked
//! for on. The service and the command's doctor share the machine, each
//! with its own way to make a request.

use crate::compose::runtime::exec::{self, Spec};
use crate::compose::runtime::fs;
use xenonet_adapter::server::{Answer, Machine, Server};
use xenonet_text::time::now_ms;

/// Each app's server, by the app's id, kept so what it found stays known.
pub struct Servers(Vec<(String, Box<dyn Server>)>);

impl Servers {
    /// Those the adapters in place bring.
    pub fn installed() -> Servers {
        Servers(xenonet_adapter::platforms().iter().filter_map(|p| Some((p.id().to_string(), p.server()?))).collect())
    }

    /// An app's, by its id.
    pub fn of(&self, app: &str) -> Option<&dyn Server> {
        self.0.iter().find(|(a, _)| a == app).map(|(_, s)| &**s)
    }

    /// The server of the app a session's id names.
    pub fn for_session(&self, id: &str) -> Option<&dyn Server> {
        self.of(id.split(':').next().unwrap_or(""))
    }
}

/// This machine, its requests made with the function given: the method, the
/// address, the JSON body if any, and how long it may take in ms.
pub struct Here<F>(pub F);

impl<F: FnMut(&str, &str, Option<&str>, f64) -> Result<Answer, String>> Machine for Here<F> {
    fn now(&mut self) -> f64 {
        now_ms()
    }
    fn run(&mut self, cmd: &str, args: &[&str]) -> String {
        let mut s = Spec::new(cmd, &args.iter().map(|a| (*a).to_string()).collect::<Vec<_>>(), 3000);
        s.max = 4 << 20;
        exec::run(&s).unwrap_or_default()
    }
    fn read_file(&mut self, path: &str) -> Option<String> {
        fs::read_text(path).ok()
    }
    fn readdir(&mut self, path: &str) -> Option<Vec<String>> {
        fs::read_dir(path).ok()
    }
    fn readlink(&mut self, path: &str) -> Option<String> {
        fs::read_link(path).ok()
    }
    fn fetch(&mut self, method: &str, url: &str, body: Option<&str>, ms: f64) -> Result<Answer, String> {
        (self.0)(method, url, body, ms)
    }
}
