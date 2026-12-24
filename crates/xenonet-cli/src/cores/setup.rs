//! core/delivery/setup.js for `xenonet doctor --live`: what live delivery
//! needs on this machine (xenonet-engine's delivery setup), with the
//! commands and files it reads, and the requests to the apps' own servers,
//! made here.

use super::native::{local_get, run};
use crate::out::Fail;
use crate::sys;
use serde_json::Value;
use xenonet_adapter::server::Answer;
use xenonet_engine::delivery::{setup, Files};
use xenonet_service::compose::runtime::fs;
use xenonet_service::compose::runtime::servers::{Here, Servers};

/// How long a session listens after its turns (LISTEN_SECONDS).
const LISTEN_SECONDS: f64 = 300.0;

fn strings(args: &[&str]) -> Vec<String> {
    args.iter().map(|a| (*a).to_string()).collect()
}

/// What the live setup asks for: a command's output (trimmed, or None;
/// through the shell on Windows, for a .cmd), the apps' own servers
/// running, and the files for the listen settings.
struct Setup;

impl setup::Host for Setup {
    fn exec(&mut self, cmd: &str, args: &[&str]) -> Option<String> {
        let r = if cfg!(windows) { run("cmd.exe", &[strings(&["/d", "/s", "/c", cmd]), strings(args)].concat(), 5000.0, None) } else { run(cmd, &strings(args), 5000.0, None) };
        r.ok().then(|| xenonet_text::text::trim(&r.stdout).to_string())
    }
    fn servers(&mut self, app: &str) -> Vec<String> {
        Servers::installed().of(app).map(|s| s.servers(&mut Here(get_only))).unwrap_or_default()
    }
}

impl Files for Setup {
    fn read_file(&mut self, path: &str) -> Result<String, String> {
        fs::read_text(path).map_err(|e| e.message)
    }
    fn mkdir_all(&mut self, dir: &str) -> Result<(), String> {
        fs::mkdir_all(dir).map_err(|e| e.message)
    }
    fn write_file(&mut self, path: &str, body: &str, mode: Option<u32>) -> Result<(), String> {
        fs::write_file(path, body.as_bytes(), mode).map_err(|e| e.message)
    }
    fn append_file(&mut self, path: &str, body: &str, mode: Option<u32>) -> Result<(), String> {
        fs::append_file(path, body.as_bytes(), mode).map_err(|e| e.message)
    }
    fn rename(&mut self, from: &str, to: &str) -> Result<(), String> {
        fs::rename(from, to).map_err(|e| e.message)
    }
}

/// A GET to a server on this machine, and nothing else.
fn get_only(method: &str, url: &str, _: Option<&str>, ms: f64) -> Result<Answer, String> {
    if method != "GET" {
        return Err("the doctor only reads from an app's server".into());
    }
    let (status, body) = local_get(url, ms)?;
    Ok(Answer { status, body })
}

/// writeListenSettings({ dir, port }): the file's path.
pub fn write_listen_settings(dir: &str, port: &Value) -> Result<String, Fail> {
    setup::write_listen_settings(&mut Setup, dir, xenonet_text::text::to_number(Some(port)), LISTEN_SECONDS).map_err(|e| Fail::error(e.0))
}

/// liveSetup({ port, listenFile })
pub fn live_setup(port: &Value, listen_file: Option<&str>) -> Result<Value, Fail> {
    Ok(setup::live_setup(&mut Setup, xenonet_text::text::to_number(Some(port)), listen_file, &sys::home()))
}
