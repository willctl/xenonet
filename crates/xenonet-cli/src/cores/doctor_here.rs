//! The doctor run on this machine, with no XenoNet to ask, which `xenonet
//! doctor` takes when nothing answers (and so the MCP servers' doctor
//! tool, which runs `xenonet doctor --json` then): the service's own run
//! (xenonet-doctor's `machine`), given what the service gives it. The
//! checks that need XenoNet running say so.

use serde_json::Value;
use xenonet_doctor::machine;

fn wait<F: std::future::Future>(f: F) -> Result<F::Output, String> {
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().map_err(|e| e.to_string())?;
    let out = rt.block_on(f);
    // A check that ran out of time may still wait on a program: the command
    // doesn't.
    rt.shutdown_background();
    Ok(out)
}

/// The launcher hooks and MCP servers run, or null when there's none.
pub fn launcher() -> Result<Value, String> {
    wait(machine::launcher())?.map_err(|e| e.get("message").map(xenonet_text::text::display).unwrap_or_default())
}

/// checkup()'s fallback: the doctor run here on these folders (config.js's,
/// with the projects folder in use), by no XenoNet. Only the installed
/// XenoNet and XenoNet Dev are stood in for, whose keys are the machine's,
/// and the demo, whose keys never are.
pub fn checkup_here(paths: &Value, demo: bool, only: Option<&[String]>) -> Result<Value, String> {
    let asks = xenonet_service::compose::doctor::asks(None, demo);
    let mut r = wait(machine::run_here(paths.clone(), crate::VERSION, asks, only))?;
    r["by"] = Value::Null;
    Ok(r)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn text(v: Option<&Value>) -> String {
        v.map(xenonet_text::text::display).unwrap_or_default()
    }

    fn tmp(name: &str) -> String {
        let d = std::env::temp_dir().join(format!("xenonet-cli-doctor-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d.to_string_lossy().into_owned()
    }

    // test/cli.test.js's case: with no XenoNet, the checks run here, and
    // the ones that need XenoNet say so.
    #[test]
    fn the_checks_run_here_on_the_folders_given() {
        let state = tmp("state");
        let chosen = tmp("code");
        let paths = json!({ "stateDir": state, "cacheDir": tmp("cache"), "projectsDir": chosen, "claudeProjectsDir": "/nowhere/claude", "codexHome": "/nowhere/codex", "homeDir": "/nowhere" });
        let r = checkup_here(&paths, false, Some(&["system.runtime".into(), "xenonet.server".into(), "system.projects".into(), "xenonet.state".into()])).unwrap();
        let got: Vec<(String, String)> = r["results"].as_array().unwrap().iter().map(|x| (text(x.get("id")), text(x.get("status")))).collect();
        assert_eq!(
            got,
            [("xenonet.server".into(), "warn".into()), ("xenonet.state".into(), "ok".into()), ("system.projects".into(), "ok".into()), ("system.runtime".into(), "ok".into())]
        );
        assert_eq!(r["results"][2]["detail"], json!(format!("{chosen}, 0 entries")));
        assert_eq!(r["by"], Value::Null);
        assert_eq!(r["summary"]["warn"], json!(1));
    }
    // The store's own standing, as the service's doctor has it: with
    // XenoNet stopped, the doctor said the state was fine here.
    #[test]
    fn a_store_this_build_doesnt_read_fails_the_state_check() {
        let state = |dir: &str| {
            let r = checkup_here(&json!({ "stateDir": dir, "homeDir": "/nowhere" }), false, Some(&["xenonet.state".into()])).unwrap();
            r["results"][0].clone()
        };
        let old = tmp("old-engine");
        std::fs::write(std::path::Path::new(&old).join("engine.sqlite"), "").unwrap();
        let other = tmp("other-version");
        std::fs::write(std::path::Path::new(&other).join("xenonet.sqlite"), "").unwrap();
        for dir in [old, other] {
            let row = state(&dir);
            assert_eq!(row["status"], json!("fail"), "{row}");
            assert!(text(row.get("fix")).starts_with("Set this machine up again"), "{row}");
        }
    }

    // A machine signing key that can't be read has its row with XenoNet
    // stopped too.
    #[test]
    fn the_signing_key_has_its_row_once_made() {
        let dir = tmp("signing-key");
        let rows = || checkup_here(&json!({ "stateDir": dir, "homeDir": "/nowhere" }), false, Some(&["network.signing".into()])).unwrap()["results"].clone();
        assert_eq!(rows(), json!([]), "no key yet");
        let identity = std::path::Path::new(&dir).join("identity");
        std::fs::create_dir_all(&identity).unwrap();
        std::fs::write(identity.join("machine-sign.key"), "not a key").unwrap();
        assert_eq!(rows()[0]["status"], json!("fail"), "{}", rows());
    }
}
