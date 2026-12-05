//! The throwaway mode's gate (docs/design/test-identity.md): whether this
//! start may run as a test run's service, and what its folder says. Only
//! the `xenonet-throwaway` binary calls it, behind the `throwaway` feature.
//! Nothing here reads the platform: the caller says what it is, so each
//! refusal is checked on any machine.
//!
//! The folder is the run's. An empty one is a new run and gets
//! `throwaway.json`: the run id, when the run ends, and the ids of the keys
//! made for it. Every later start must match all three. That is what tells
//! a test run's folder from a real one on Linux, where a real identity is
//! file keys too.

use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use xenonet_id::keys::HostKey;
use xenonet_id::sign::{KeyHome, SeedSigner, Signer};

pub const FILE: &str = "throwaway.json";
/// The binary's name, which it checks of itself.
pub const BINARY: &str = "xenonet-throwaway";
/// The instance a test run's service is.
pub const INSTANCE: &str = "throwaway";
/// A run lasts this long unless `XENONET_THROWAWAY_HOURS` says otherwise.
pub const DEFAULT_HOURS: i64 = 12;
/// The longest a run may last, whatever is asked.
pub const MAX_HOURS: i64 = 72;
/// In the binary of this mode and no other: the release check looks for it.
pub const MARKER: &str = "xenonet-throwaway-mode-marker";

/// What a start says of itself.
pub struct Start<'a> {
    /// The running program's file name.
    pub exe: &'a str,
    /// Whether the platform is Linux, which the caller reads from its build.
    pub linux: bool,
    pub run: &'a str,
    pub instance: Option<&'a str>,
    pub demo: bool,
    /// Whether `XENONET_STATE_DIR` was given.
    pub state_dir_given: bool,
    pub state_dir: &'a Path,
    /// The folders every instance uses by default, which are never a run's.
    pub defaults: &'a [PathBuf],
    pub now: i64,
    pub hours: i64,
}

/// The run's record, as the folder keeps it.
#[derive(Debug, PartialEq, Eq)]
pub struct Run {
    pub run: String,
    pub until: i64,
}

fn refuse<T>(why: impl Into<String>) -> Result<T, String> {
    Err(format!("the throwaway mode refuses to start: {}", why.into()))
}

fn run_id_ok(id: &str) -> bool {
    !id.is_empty() && id.len() <= 64 && id.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

/// The key files of a run and where they live under the state folder: the
/// machine key, the device key and the host key. Each is made for the run
/// at its first start, and its id is recorded.
fn key_files(state: &Path) -> [(&'static str, PathBuf); 3] {
    [("machine", state.join("identity").join("machine-sign.key")), ("device", state.join("identity").join("device-sign.key")), ("host", state.join("network").join("host.key"))]
}

/// The id of the key a file holds, read from its secret and not from what
/// the file says of itself; None when it isn't a software key (a sealed or
/// hardware one, which no test run has).
fn key_id(file: &Path) -> Option<String> {
    let v: Value = serde_json::from_str(&std::fs::read_to_string(file).ok()?).ok()?;
    if let Some(seed) = v["seed"].as_str().and_then(xenonet_id::codec::unb64_n::<32>) {
        return Some(SeedSigner::from_seed(&seed, KeyHome::File).ok()?.public().id());
    }
    let (sign, seal) = (v["sign"].as_str().and_then(xenonet_id::codec::unb64_n::<32>)?, v["seal"].as_str().and_then(xenonet_id::codec::unb64_n::<32>)?);
    Some(HostKey::from_secrets(&sign, seal).ok()?.key_id())
}

fn make_key(name: &str, file: &Path) -> Result<(), String> {
    let made = if name == "host" { HostKey::load_or_create(file).map(|_| ()) } else { SeedSigner::load_or_create(file).map(|_| ()) };
    made.map_err(|e| format!("a key for the run couldn't be made: {}", e.message))
}

/// `path` with links followed as far as it exists: its nearest existing
/// ancestor, resolved, and the rest as written. So a folder that isn't
/// there yet is compared where it would be made.
fn resolved(path: &Path) -> PathBuf {
    let mut rest = Vec::new();
    let mut at = path.to_path_buf();
    loop {
        if let Ok(real) = std::fs::canonicalize(&at) {
            return rest.iter().rev().fold(real, |p, part| p.join(part));
        }
        match (at.file_name().map(std::ffi::OsStr::to_owned), at.parent().map(Path::to_path_buf)) {
            (Some(name), Some(parent)) => {
                rest.push(name);
                at = parent;
            }
            _ => return path.to_path_buf(),
        }
    }
}

/// Whether `dir` is, is inside, or holds one of `defaults` (compared after
/// links are followed, for a folder not made yet too).
fn in_a_default(dir: &Path, defaults: &[PathBuf]) -> bool {
    let dir = resolved(dir);
    defaults.iter().any(|d| {
        let d = resolved(d);
        dir.starts_with(&d) || d.starts_with(&dir)
    })
}

/// Lets the start through, writing `throwaway.json` and the run's keys when
/// the folder is new, or says why not.
pub fn check(s: &Start<'_>) -> Result<Run, String> {
    if s.exe != BINARY {
        return refuse(format!("this program is {}, and only {BINARY} runs it", s.exe));
    }
    if !s.linux {
        return refuse("it runs on Linux only");
    }
    if s.demo {
        return refuse("a demo instance isn't a test run");
    }
    if s.instance != Some(INSTANCE) {
        return refuse(format!("XENONET_INSTANCE must be {INSTANCE}"));
    }
    if !s.state_dir_given {
        return refuse("XENONET_STATE_DIR must name the run's own folder");
    }
    if !run_id_ok(s.run) {
        return refuse("XENONET_THROWAWAY must be a run id of lowercase letters, digits and dashes");
    }
    // Read as written: `..` and a relative path would be resolved against
    // wherever this runs, and a folder that isn't there yet can't be.
    if !s.state_dir.is_absolute() || s.state_dir.components().any(|c| matches!(c, std::path::Component::ParentDir)) {
        return refuse("XENONET_STATE_DIR must be an absolute path with no `..` in it");
    }
    // Before anything is made: a real XenoNet's folder is never made or
    // touched.
    if in_a_default(s.state_dir, s.defaults) {
        return refuse("that folder is one a real XenoNet uses");
    }
    std::fs::create_dir_all(s.state_dir).map_err(|e| format!("the state folder couldn't be made: {e}"))?;
    let file = s.state_dir.join(FILE);
    let empty = std::fs::read_dir(s.state_dir).map_err(|e| e.to_string())?.next().is_none();
    if empty {
        let until = s.hours.clamp(1, MAX_HOURS).checked_mul(3_600_000).and_then(|ms| s.now.checked_add(ms)).ok_or("the run's end time doesn't fit")?;
        let mut keys = serde_json::Map::new();
        for (name, path) in key_files(s.state_dir) {
            make_key(name, &path)?;
            keys.insert(name.into(), json!(key_id(&path).ok_or("the run's key can't be read back")?));
        }
        let text = json!({ "v": 1, "run": s.run, "until": until, "keys": keys });
        xenonet_id::keys::write_private(&file, format!("{}\n", serde_json::to_string_pretty(&text).unwrap_or_default()).as_bytes()).map_err(|e| e.message)?;
        return Ok(Run { run: s.run.into(), until });
    }
    let Ok(text) = std::fs::read_to_string(&file) else {
        return refuse("that folder holds files and isn't a test run's (there is no throwaway.json)");
    };
    let Ok(v) = serde_json::from_str::<Value>(&text) else { return refuse("throwaway.json isn't readable") };
    if v["run"].as_str() != Some(s.run) {
        return refuse("that folder is another run's");
    }
    let until = v["until"].as_i64().unwrap_or(0);
    if s.now >= until {
        return refuse("the run's time is up");
    }
    for (name, path) in key_files(s.state_dir) {
        // Both must be there and the same: a missing record or a missing
        // file is no match.
        match (key_id(&path), v["keys"][name].as_str()) {
            (Some(have), Some(recorded)) if have == recorded => {}
            _ => return refuse(format!("the {name} key isn't the one made for this run")),
        }
    }
    // The root key is made when the person is founded, so it's recorded the
    // first time it's seen and every later start must find the same one. It
    // must be a software key (a sealed or hardware one is no test run's).
    let root = s.state_dir.join("identity").join("root.json");
    if root.exists() {
        let Some(id) = key_id(&root) else { return refuse("root.json isn't a software key made for a test run") };
        match v["root"].as_str() {
            Some(recorded) if recorded != id => return refuse("the root key isn't the one this run founded"),
            Some(_) => {}
            None => {
                let mut kept = v.clone();
                kept["root"] = json!(id);
                std::fs::write(&file, format!("{}\n", serde_json::to_string_pretty(&kept).unwrap_or_default())).map_err(|e| format!("throwaway.json couldn't be updated: {e}"))?;
            }
        }
    }
    Ok(Run { run: s.run.into(), until })
}

/// The folders a real XenoNet or XenoNet Dev uses on `home`, which a test
/// run never takes.
pub fn defaults(home: &str, xdg_state: Option<&str>, xdg_cache: Option<&str>) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for name in ["XenoNet", "XenoNet Dev"] {
        for (kind, xdg) in [("state", xdg_state), ("cache", xdg_cache)] {
            out.push(PathBuf::from(xenonet_os::dirs::app_dir(kind, xdg, None, "linux", home, name)));
        }
    }
    out
}

/// The step the `xenonet-throwaway` binary runs on its config before
/// anything is built from it: the gate, then the mode. Exits the process
/// when the run's time is up.
pub fn prepare(config: &mut xenonet_http::config::Config, exe: &str) -> Result<(), String> {
    let get = |k: &str| std::env::var(k).ok().filter(|v| !v.is_empty());
    let run = get("XENONET_THROWAWAY").unwrap_or_default();
    let hours = get("XENONET_THROWAWAY_HOURS").and_then(|h| h.parse::<i64>().ok()).unwrap_or(DEFAULT_HOURS);
    let defaults = defaults(&config.home, get("XDG_STATE_HOME").as_deref(), get("XDG_CACHE_HOME").as_deref());
    let now = xenonet_net::node::now_ms() as i64;
    let start = Start {
        exe,
        linux: cfg!(target_os = "linux"),
        run: &run,
        instance: config.instance.as_deref(),
        demo: config.demo,
        state_dir_given: get("XENONET_STATE_DIR").is_some(),
        state_dir: Path::new(&config.state_dir),
        defaults: &defaults,
        now,
        hours,
    };
    let ran = check(&start)?;
    config.throwaway = true;
    let wait = u64::try_from(ran.until - now).unwrap_or(0);
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(wait));
        eprintln!("[xenonet] the throwaway run's time is up");
        std::process::exit(0);
    });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("xenonet-throwaway-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    fn start<'a>(state: &'a Path, defaults: &'a [PathBuf]) -> Start<'a> {
        Start { exe: BINARY, linux: true, run: "run-1", instance: Some(INSTANCE), demo: false, state_dir_given: true, state_dir: state, defaults, now: 1_000, hours: 12 }
    }

    #[test]
    fn a_new_folder_becomes_the_runs_and_the_same_run_may_start_again() {
        let d = dir("new");
        let run = check(&start(&d, &[])).unwrap();
        assert_eq!(run.until, 1_000 + 12 * 3_600_000);
        let kept: Value = serde_json::from_str(&std::fs::read_to_string(d.join(FILE)).unwrap()).unwrap();
        assert_eq!(kept["run"], "run-1");
        assert_eq!(kept["keys"].as_object().unwrap().len(), 3, "the run's keys are recorded");
        let mut again = start(&d, &[]);
        again.now = 5_000;
        assert_eq!(check(&again).unwrap().until, run.until, "the end time doesn't move");
        assert!(crate::serve::refuses_normal_start(&d.to_string_lossy(), false).is_some(), "and a normal start of it is refused");
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn each_thing_that_isnt_a_test_run_refuses() {
        let d = dir("refuse");
        let base = start(&d, &[]);
        for (what, s) in [
            ("another program", Start { exe: "xenonet", ..start(&d, &[]) }),
            ("not linux", Start { linux: false, ..start(&d, &[]) }),
            ("demo", Start { demo: true, ..start(&d, &[]) }),
            ("installed", Start { instance: Some("installed"), ..start(&d, &[]) }),
            ("no instance", Start { instance: None, ..start(&d, &[]) }),
            ("no folder named", Start { state_dir_given: false, ..start(&d, &[]) }),
            ("a bad run id", Start { run: "Run 1", ..start(&d, &[]) }),
            ("no run id", Start { run: "", ..start(&d, &[]) }),
        ] {
            assert!(check(&s).is_err(), "{what} must refuse");
        }
        assert!(!d.join(FILE).exists(), "a refused start writes nothing");
        assert!(check(&base).is_ok());
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn a_real_ones_folder_is_refused_however_it_is_reached() {
        let real = dir("real");
        std::fs::create_dir_all(real.join("sub")).unwrap();
        let defaults = [real.clone()];
        assert!(check(&start(&real, &defaults)).is_err(), "a default folder");
        assert!(check(&start(&real.join("sub"), &defaults)).is_err(), "inside one");
        let link = dir("link");
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(&real, &link).unwrap();
            assert!(check(&start(&link, &defaults)).is_err(), "a link to one");
        }
        let _ = std::fs::remove_file(&link);
        let _ = std::fs::remove_dir_all(real);
    }

    #[test]
    fn a_folder_that_holds_files_but_no_throwaway_json_is_refused() {
        let d = dir("files");
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("store.db"), b"x").unwrap();
        assert!(check(&start(&d, &[])).unwrap_err().contains("isn't a test run's"));
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn another_run_a_foreign_key_or_a_past_end_is_refused() {
        let d = dir("later");
        check(&start(&d, &[])).unwrap();
        let other = Start { run: "run-2", ..start(&d, &[]) };
        assert!(check(&other).unwrap_err().contains("another run's"));
        let late = Start { now: 1_000 + 13 * 3_600_000, ..start(&d, &[]) };
        assert!(check(&late).unwrap_err().contains("time is up"));
        // A real Linux identity is file keys too: another key's id gives it away.
        let device = d.join("identity").join("device-sign.key");
        std::fs::remove_file(&device).unwrap();
        SeedSigner::load_or_create(&device).unwrap();
        assert!(check(&start(&d, &[])).unwrap_err().contains("device key"));
        let _ = std::fs::remove_dir_all(d);
    }

    // The path is built from a Unix root; the mode runs on Linux only.
    #[cfg(unix)]
    #[test]
    fn a_relative_folder_or_one_with_a_dot_dot_is_refused_before_it_is_resolved() {
        let real = dir("dotdot-real");
        std::fs::create_dir_all(real.join("state").join("XenoNet Dev")).unwrap();
        // Its own components, without `/` or a drive, so this also builds on Windows.
        let inside: std::path::PathBuf = real.components().filter(|c| matches!(c, std::path::Component::Normal(_))).collect();
        let sneaky = std::env::temp_dir().join("xenonet-nx").join("..").join("..").join(inside).join("state").join("XenoNet Dev");
        let defaults = [real.join("state")];
        assert!(check(&start(&sneaky, &defaults)).unwrap_err().contains("absolute path"));
        assert!(check(&start(Path::new("run-folder"), &[])).unwrap_err().contains("absolute path"));
        assert!(!Path::new("run-folder").exists());
        // The same folder, written plainly, is a default and refused as one.
        assert!(check(&start(&real.join("state").join("XenoNet Dev"), &defaults)).unwrap_err().contains("real XenoNet"));
        let _ = std::fs::remove_dir_all(real);
    }

    #[test]
    fn a_missing_record_or_key_file_is_no_match_and_a_default_is_refused_before_it_is_made() {
        let d = dir("gaps");
        check(&start(&d, &[])).unwrap();
        // No record of the key and no file for it: both missing used to pass.
        let mut kept: Value = serde_json::from_str(&std::fs::read_to_string(d.join(FILE)).unwrap()).unwrap();
        kept["keys"].as_object_mut().unwrap().remove("device");
        std::fs::write(d.join(FILE), kept.to_string()).unwrap();
        std::fs::remove_file(d.join("identity").join("device-sign.key")).unwrap();
        assert!(check(&start(&d, &[])).unwrap_err().contains("device key"));
        let _ = std::fs::remove_dir_all(&d);
        // A folder inside a real one that isn't there yet is refused and not made.
        let real = dir("gaps-real");
        let inside = real.join("state").join("run");
        assert!(check(&start(&inside, std::slice::from_ref(&real))).is_err());
        assert!(!real.exists(), "nothing of a real XenoNet's was made");
    }

    #[test]
    fn a_run_lasts_at_most_three_days_however_it_is_asked_for() {
        let d = dir("hours");
        let long = Start { hours: i64::MAX, now: 1_000, ..start(&d, &[]) };
        assert_eq!(check(&long).unwrap().until, 1_000 + MAX_HOURS * 3_600_000);
        let _ = std::fs::remove_dir_all(&d);
        let near_the_end = Start { hours: 5, now: i64::MAX - 10, ..start(&d, &[]) };
        assert!(check(&near_the_end).is_err(), "an end that overflows is refused, not wrapped");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn the_first_root_key_seen_is_recorded_and_no_other_takes_its_place() {
        let d = dir("rootid");
        check(&start(&d, &[])).unwrap();
        let root = d.join("identity").join("root.json");
        let write = |seed: [u8; 32]| std::fs::write(&root, json!({ "v": 1, "kind": "file", "seed": xenonet_id::codec::b64(&seed) }).to_string()).unwrap();
        write([1; 32]);
        assert!(check(&start(&d, &[])).is_ok(), "founded: recorded");
        let kept: Value = serde_json::from_str(&std::fs::read_to_string(d.join(FILE)).unwrap()).unwrap();
        assert!(kept["root"].is_string());
        assert!(check(&start(&d, &[])).is_ok(), "the same root again");
        write([2; 32]);
        assert!(check(&start(&d, &[])).unwrap_err().contains("root key"), "another root, a real one's say, is refused");
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn a_root_key_that_isnt_a_software_key_is_refused() {
        let d = dir("root");
        check(&start(&d, &[])).unwrap();
        std::fs::write(d.join("identity").join("root.json"), r#"{"v":1,"kind":"sealed","to":"x","sealed":"x"}"#).unwrap();
        assert!(check(&start(&d, &[])).unwrap_err().contains("root.json"));
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn the_marker_names_the_mode() {
        assert!(MARKER.contains("throwaway"));
    }
}
