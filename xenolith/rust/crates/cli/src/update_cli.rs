//! `xenolith update`: installs the newest published release over this one. Nothing to answer and
//! nothing to build, so an agent can run it as well as a person.
//!
//!   xenolith update [--check | --reinstall] [--json]
//!     --check       only says whether there is a newer release (exit 0 either way)
//!     --reinstall   installs the newest release even when it is the one here, which connects the
//!                   apps again (`xenolith doctor` says when one has lost its connection)
//!
//! It takes a published `xenolith-v<version>` release of XenoNet's repository, never a draft or a
//! prerelease, over HTTPS with the system's curl; checks the archive against the release's
//! SHA256SUMS; unpacks it into a private temporary folder; checks that the program in it is that
//! version; and runs its installer, which keeps every setting and leaves the shared context alone.
//! It never goes back to an older version. A machine without Xenolith starts from
//! xenolith/install.sh or install.ps1, which do the same.

use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use xenolith_core::paths::AppPaths;
use xenolith_core::text::{random_hex, sha256_hex};
use xenolith_core::{VERSION, embed};

const RELEASES: &str = "https://api.github.com/repos/willctl/xenonet/releases?per_page=50";
const DOWNLOADS: &str = "https://github.com/willctl/xenonet/releases/download";

fn target() -> Option<&'static str> {
    match (std::env::consts::OS, std::env::consts::ARCH) {
        ("macos", "aarch64") => Some("darwin-arm64"),
        ("macos", "x86_64") => Some("darwin-x64"),
        ("linux", "x86_64") => Some("linux-x64"),
        // Windows on Arm runs the x64 programs.
        ("windows", _) => Some("win32-x64"),
        _ => None,
    }
}

/// "2.10.0" as numbers. A prerelease ("2.2.0-rc.1") is not one an update takes.
fn numbers(v: &str) -> Option<[u64; 3]> {
    let mut parts = v.split('.').map(|p| p.parse::<u64>().ok().filter(|_| p.bytes().all(|b| b.is_ascii_digit())));
    let n = [parts.next()??, parts.next()??, parts.next()??];
    parts.next().is_none().then_some(n)
}

fn archive(version: &str, target: &str) -> String {
    format!("xenolith-{version}-{target}.{}", if target.starts_with("win32") { "zip" } else { "tar.gz" })
}

/// The newest published version that has this machine's archive and the sums to check it by.
fn newest(releases: &Value, target: &str) -> Option<String> {
    let mut found: Vec<([u64; 3], String)> = releases
        .as_array()
        .into_iter()
        .flatten()
        .filter(|r| r["draft"] == false && r["prerelease"] == false)
        .filter_map(|r| {
            let v = r["tag_name"].as_str()?.strip_prefix("xenolith-v")?;
            let n = numbers(v)?;
            let has = |name: &str| r["assets"].as_array().is_some_and(|a| a.iter().any(|x| x["name"] == name));
            (has("SHA256SUMS") && has(&archive(v, target))).then(|| (n, v.to_string()))
        })
        .collect();
    found.sort();
    found.pop().map(|(_, v)| v)
}

/// The sum SHA256SUMS gives `name`.
fn sum_of<'a>(sums: &'a str, name: &str) -> Option<&'a str> {
    sums.lines().filter_map(|l| l.split_once(char::is_whitespace)).find(|(_, f)| f.trim_start().trim_start_matches('*') == name).map(|(s, _)| s)
}

/// Where releases come from: (the list, the downloads). XENOLITH_RELEASES names a server on this
/// machine in their place, for the tests; anything else there is refused, not used.
fn source() -> Result<(String, String), String> {
    match std::env::var("XENOLITH_RELEASES").ok().filter(|s| !s.is_empty()) {
        None => Ok((RELEASES.into(), DOWNLOADS.into())),
        Some(base) => {
            let port = base.strip_prefix("http://127.0.0.1:").and_then(|p| p.parse::<u16>().ok()).ok_or("XENOLITH_RELEASES may only be http://127.0.0.1:<port>")?;
            Ok((format!("http://127.0.0.1:{port}/releases"), format!("http://127.0.0.1:{port}/download")))
        }
    }
}

fn hidden(mut c: Command) -> Command {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    c.stdin(Stdio::null());
    c
}

/// GET `url`, into `to` when given. Only HTTPS, redirects included, but for a test's own server.
fn get(url: &str, to: Option<&Path>) -> Result<Vec<u8>, String> {
    let mut c = Command::new(embed::curl());
    // -q must be first: no curl settings of the person's.
    c.args(["-q", "-fsSL", "--retry", "3", "--connect-timeout", "20", "--max-time", "600", "-A", "xenolith-update"]);
    if url.starts_with("https://") {
        c.args(["--proto", "=https", "--proto-redir", "=https"]);
    } else {
        c.args(["--noproxy", "*"]);
    }
    if let Some(f) = to {
        c.arg("-o").arg(f);
    }
    let out = hidden(c).arg(url).output().map_err(|e| format!("could not run curl ({}): {e}", embed::curl().display()))?;
    if !out.status.success() {
        return Err(format!("could not get {url}: {}", String::from_utf8_lossy(&out.stderr).trim()));
    }
    Ok(out.stdout)
}

/// Windows' own tar reads a zip; a Git or MSYS tar earlier on PATH would not.
fn tar() -> PathBuf {
    if cfg!(windows) { PathBuf::from(std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into())).join("System32").join("tar.exe") } else { "tar".into() }
}

/// A temporary folder of this run's own, gone when it ends.
struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Result<Scratch, String> {
        let dir = AppPaths::current().cache_dir.join(format!("update-{}", random_hex(16)));
        let made = std::fs::create_dir_all(dir.parent().unwrap_or(&dir)).and_then(|_| {
            #[cfg_attr(not(unix), allow(unused_mut))]
            let mut b = std::fs::DirBuilder::new();
            #[cfg(unix)]
            std::os::unix::fs::DirBuilderExt::mode(&mut b, 0o700);
            b.create(&dir)
        });
        made.map(|_| Scratch(dir.clone())).map_err(|e| format!("cannot make {}: {e}", dir.display()))
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Downloads `version` and checks it. Returns the unpacked folder's `xenolith`.
fn fetch(downloads: &str, version: &str, target: &str, into: &Path) -> Result<PathBuf, String> {
    let name = archive(version, target);
    let base = format!("{downloads}/xenolith-v{version}");
    let sums = String::from_utf8(get(&format!("{base}/SHA256SUMS"), None)?).map_err(|e| e.to_string())?;
    let want = sum_of(&sums, &name).ok_or_else(|| format!("the release's SHA256SUMS does not name {name}"))?;
    let file = into.join(&name);
    get(&format!("{base}/{name}"), Some(&file))?;
    let bytes = std::fs::read(&file).map_err(|e| e.to_string())?;
    let got = sha256_hex(&bytes);
    if got != want.to_ascii_lowercase() {
        return Err(format!("{name} is not what the release's SHA256SUMS says (its hash is {got}): nothing was installed"));
    }
    let mut c = Command::new(tar());
    c.arg("-xf").arg(&file).arg("-C").arg(into);
    let out = hidden(c).output().map_err(|e| format!("could not run tar: {e}"))?;
    if !out.status.success() {
        return Err(format!("could not unpack {name}: {}", String::from_utf8_lossy(&out.stderr).trim()));
    }
    let program = into.join(format!("xenolith-{version}-{target}")).join(format!("xenolith{}", std::env::consts::EXE_SUFFIX));
    let mut c = Command::new(&program);
    c.arg("--version");
    let out = hidden(c).output().map_err(|e| format!("{version} does not run on this machine: {e}"))?;
    let said = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if !out.status.success() || said.split_whitespace().next_back() != Some(version) {
        return Err(format!("{version} does not run on this machine: {}", if said.is_empty() { String::from_utf8_lossy(&out.stderr).trim().to_string() } else { said }));
    }
    Ok(program)
}

/// Err: (what went wrong).
fn update(args: &[String]) -> Result<i32, String> {
    let has = |f: &str| args.iter().any(|a| a == f);
    let json_out = has("--json");
    // The tests' installs go into a fake home, as `xenolith install --sandbox` does.
    let sandbox = args.iter().position(|a| a == "--sandbox").and_then(|i| args.get(i + 1));
    let target = target().ok_or("there is no release for this system: build it from source (xenolith/README.md)")?;
    let (list, downloads) = source()?;
    let releases: Value = serde_json::from_slice(&get(&list, None)?).map_err(|e| format!("the list of releases could not be read: {e}"))?;
    let latest = newest(&releases, target).ok_or("no published release has a build for this machine")?;
    let newer = numbers(&latest) > numbers(VERSION);
    let again = has("--reinstall") && numbers(&latest) == numbers(VERSION);
    if !(newer || again) || has("--check") {
        if json_out {
            println!("{}", json!({ "version": VERSION, "latest": latest, "update": newer }));
        } else if newer {
            println!("Xenolith {latest} is out; this is {VERSION}. `{} update` installs it.", xenolith_core::agents::xenolith());
        } else {
            println!("Xenolith {VERSION} is up to date.");
        }
        return Ok(0);
    }
    let say = |m: String| if json_out { eprintln!("{m}") } else { println!("{m}") };
    say(if again { format!("Installing Xenolith {latest} again") } else { format!("Updating Xenolith {VERSION} to {latest}") });
    let dir = Scratch::new()?;
    let program = fetch(&downloads, &latest, target, &dir.0)?;
    say("Downloaded and checked. Installing.".into());
    let mut c = Command::new(&program);
    c.arg("install").current_dir(program.parent().unwrap_or(&dir.0)).stdin(Stdio::null());
    if let Some(s) = sandbox {
        c.arg("--sandbox").arg(s);
    }
    if json_out {
        c.stdout(Stdio::null());
    }
    let status = c.status().map_err(|e| format!("the installer did not start: {e}"))?;
    if !status.success() {
        return Err("the installer reported a problem (above). Run this again with --reinstall once that is fixed; your settings and shared context are as they were".into());
    }
    if json_out {
        println!("{}", json!({ "version": latest, "was": VERSION, "updated": true }));
    } else {
        println!("\nXenolith is {latest} now (it was {VERSION}).");
    }
    Ok(0)
}

pub fn run(args: &[String]) -> ! {
    let mut rest = args.iter();
    while let Some(a) = rest.next() {
        match a.as_str() {
            "--check" | "--json" | "--reinstall" => {}
            "--sandbox" if rest.next().is_some() => {}
            _ => {
                eprintln!("usage: xenolith update [--check | --reinstall] [--json]");
                std::process::exit(2)
            }
        }
    }
    match update(args) {
        Ok(code) => std::process::exit(code),
        Err(e) => {
            eprintln!("xenolith update: {e}");
            std::process::exit(1)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_newest_published_release_with_this_machines_build() {
        let release = |tag: &str, draft: bool, pre: bool, assets: &[&str]| json!({ "tag_name": tag, "draft": draft, "prerelease": pre, "assets": assets.iter().map(|n| json!({ "name": n })).collect::<Vec<_>>() });
        let linux = |v: &str| archive(v, "linux-x64");
        let list = json!([
            release("v9.0.0", false, false, &["SHA256SUMS"]), // XenoNet's own
            release("xenolith-v2.12.0", true, false, &["SHA256SUMS", &linux("2.12.0")]),
            release("xenolith-v2.11.0", false, true, &["SHA256SUMS", &linux("2.11.0")]),
            release("xenolith-v2.10.1", false, false, &["SHA256SUMS", "xenolith-2.10.1-win32-x64.zip"]),
            release("xenolith-v2.9.0", false, false, &["SHA256SUMS", &linux("2.9.0")]),
            release("xenolith-v2.10.0", false, false, &["SHA256SUMS", &linux("2.10.0")]),
            release("xenolith-v../../x", false, false, &["SHA256SUMS"]),
        ]);
        assert_eq!(newest(&list, "linux-x64").as_deref(), Some("2.10.0"), "by number, not by text");
        assert_eq!(newest(&list, "win32-x64").as_deref(), Some("2.10.1"));
        assert_eq!(newest(&list, "darwin-x64"), None);
        assert_eq!(newest(&json!({ "message": "rate limited" }), "linux-x64"), None);
        for bad in ["2.2", "2.2.0.1", "2.2.0-rc.1", "2.+2.0", ""] {
            assert_eq!(numbers(bad), None, "{bad}");
        }
    }

    #[test]
    fn a_sum_is_the_named_files_alone() {
        let sums = "aa  xenolith-2.2.0-linux-x64.tar.gz\nbb *xenolith-2.2.0-win32-x64.zip\n";
        assert_eq!(sum_of(sums, "xenolith-2.2.0-linux-x64.tar.gz"), Some("aa"));
        assert_eq!(sum_of(sums, "xenolith-2.2.0-win32-x64.zip"), Some("bb"));
        assert_eq!(sum_of(sums, "linux-x64.tar.gz"), None);
    }
}
