//! The components this XenoNet could update to, from the latest release's components.json, and their downloads:
//! only from the release's own address, written to a temporary file no
//! bigger than the release says, and kept only when its SHA-256 is the
//! release's.

use crate::host::Feed;
use crate::packages::{current_component, digest, is_sha, newer, package_info, MAX_PACKAGE};
use crate::runtime::{runtime_dir, Env, Machine};
use regex::Regex;
use serde_json::{json, Value};
use std::io::Write;
use std::sync::OnceLock;
use xenonet_os::error::Failure;
use xenonet_os::files::{self, FsError};
use xenonet_os::nodepath::NATIVE;
use xenonet_text::text::display;

pub const FEED: &str = "https://github.com/willctl/xenonet/releases/latest/download/components.json";
const DOWNLOADS: &str = "https://github.com/willctl/xenonet/releases/latest/download/";

// A body that isn't JSON fails as a SyntaxError.
fn syntax_error() -> serde_json::Map<String, Value> {
    let mut m = serde_json::Map::new();
    m.insert("name".into(), json!("SyntaxError"));
    m
}

fn file_re() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| Regex::new(r"^XenoNet-(service|tools)-[A-Za-z0-9_.-]+\.tar\.gz$").expect("a fixed pattern"))
}

fn url_re() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| Regex::new(r"^https://github\.com/willctl/xenonet/releases/latest/download/XenoNet-[A-Za-z0-9_.-]+\.tar\.gz$").expect("a fixed pattern"))
}

fn size_ok(v: Option<&Value>) -> bool {
    v.and_then(Value::as_f64).is_some_and(|n| n.fract() == 0.0 && n.abs() <= 9007199254740991.0 && n >= 1.0 && n <= MAX_PACKAGE as f64)
}

/// What the latest release has for this machine.
#[derive(Debug, PartialEq)]
pub enum Published {
    /// A release without the feed, or no release: no packages at all.
    Nothing,
    /// Packages, and none for this machine's system and processor.
    NotHere,
    /// This machine's packages, each with the version installed now and
    /// whether it's newer.
    Here(Vec<Value>),
}

/// The packages of the latest release for this machine.
pub async fn component_updates(feed: &dyn Feed, env: &Env, m: &Machine) -> Result<Published, Failure> {
    let res = feed.get(FEED, 20000.0).await?;
    if res.status == 404 {
        return Ok(Published::Nothing);
    }
    if !res.ok() {
        return Err(Failure::msg("XenoNet could not check component updates. Try again later."));
    }
    let manifest = xenonet_text::json::parse(&String::from_utf8_lossy(&res.body)).map_err(|e| Failure::with(e.to_string(), syntax_error()))?;
    let packages = match (manifest.get("format"), manifest.get("packages")) {
        (Some(f), Some(Value::Array(p))) if f == &json!(1) => p.clone(),
        _ => return Err(Failure::msg("Invalid component update manifest.")),
    };
    let mut out = Vec::new();
    for item in packages.iter().filter(|i| i.get("platform").and_then(Value::as_str) == Some(m.platform.as_str()) && i.get("arch").and_then(Value::as_str) == Some(m.arch.as_str()))
    {
        package_info(Some(item), &m.platform, &m.arch).map_err(Failure::msg)?;
        let file = item.get("file").map_or_else(|| "undefined".into(), display);
        if !file_re().is_match(&file) || !size_ok(item.get("size")) || !is_sha(item.get("sha256")) {
            return Err(Failure::msg("Invalid component download."));
        }
        let component = display(&item["component"]);
        let current = current_component(&component, env, m)?;
        let available = match &current {
            None => true,
            Some(c) => newer(item.get("version"), c.get("version")).map_err(Failure::msg)?,
        };
        let mut o = item.as_object().cloned().unwrap_or_default();
        o.insert("current".into(), current.as_ref().and_then(|c| c.get("version")).cloned().unwrap_or(Value::Null));
        o.insert("available".into(), json!(available));
        o.insert("url".into(), json!(format!("{DOWNLOADS}{file}")));
        out.push(Value::Object(o));
    }
    Ok(if out.is_empty() { Published::NotHere } else { Published::Here(out) })
}

fn valid(file: &str, size: f64, sha: &str) -> Result<bool, FsError> {
    let meta = std::fs::metadata(file).map_err(|e| FsError::of(e, "stat", file))?;
    if meta.len() as f64 != size {
        return Ok(false);
    }
    let bytes = std::fs::read(file).map_err(|e| FsError::of(e, "open", file))?;
    Ok(digest(&bytes) == sha)
}

/// Where a component's download goes, after checking where it comes
/// from: its file, and whether a good copy is there already (a bad one is
/// taken away).
pub fn download_plan(item: &Value, env: &Env, m: &Machine) -> Result<(String, bool), FsError> {
    let url = item.get("url").map_or_else(|| "undefined".into(), display);
    if !url_re().is_match(&url) {
        return Err(files::said("Unexpected component download address."));
    }
    if !is_sha(item.get("sha256")) || !size_ok(item.get("size")) {
        return Err(files::said("Invalid component download."));
    }
    let sha = display(&item["sha256"]);
    let size = item["size"].as_f64().unwrap_or(0.0);
    let dir = NATIVE.join(&[&runtime_dir(env, m), "downloads"]);
    files::mkdir_p(&dir, Some(0o700))?;
    let file = NATIVE.join(&[&dir, &format!("{sha}.tar.gz")]);
    if files::exists(&file) && !valid(&file, size, &sha)? {
        files::unlink(&file)?;
    }
    let have = files::exists(&file);
    Ok((file, have))
}

/// A download under way: written to a temporary file of its own, refused
/// past the size the release says, and kept only when it's whole and its
/// SHA-256 is the release's.
pub struct Download {
    file: String,
    tmp: String,
    out: Option<std::fs::File>,
    size: f64,
    sha256: String,
    got: f64,
}

impl Download {
    pub fn new(file: &str, size: f64, sha256: &str) -> Result<Self, FsError> {
        let mut b = [0u8; 16];
        getrandom::fill(&mut b).expect("the system's random numbers");
        let tmp = format!("{file}.{}.tmp", xenonet_text::utf16::hex(&b));
        let mut o = std::fs::OpenOptions::new();
        o.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            o.mode(0o600);
        }
        let out = o.open(&tmp).map_err(|e| FsError::of(e, "open", &tmp))?;
        Ok(Download { file: file.into(), tmp, out: Some(out), size, sha256: sha256.into(), got: 0.0 })
    }

    pub fn write(&mut self, chunk: &[u8]) -> Result<(), FsError> {
        self.got += chunk.len() as f64;
        if self.got > self.size {
            return Err(files::said("Component download exceeds its expected size."));
        }
        let tmp = self.tmp.clone();
        self.out.as_mut().ok_or_else(|| files::said("the download is over"))?.write_all(chunk).map_err(|e| FsError::of(e, "write", &tmp))
    }

    /// Checks what came and puts it in place.
    pub fn finish(&mut self) -> Result<String, FsError> {
        if let Some(f) = self.out.take() {
            f.sync_all().ok();
        }
        if !valid(&self.tmp, self.size, &self.sha256)? {
            return Err(files::said("Component download failed its hash or size check. Try again."));
        }
        files::rename(&self.tmp, &self.file)?;
        Ok(self.file.clone())
    }

    /// Takes the temporary file away, whatever happened.
    pub fn discard(&mut self) {
        self.out.take();
        let _ = files::rm_rf(&self.tmp);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const AT: &str = "https://github.com/willctl/xenonet/releases/latest/download/";

    fn place(name: &str) -> (std::path::PathBuf, Env, Machine) {
        let dir = std::env::temp_dir().join(format!("xenonet-updates-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mut env = Env::new();
        env.insert("XENONET_RUNTIME_DIR".into(), json!(dir.join("runtime").to_string_lossy()));
        let m = Machine { platform: "linux".into(), arch: "x64".into(), home: dir.to_string_lossy().into_owned() };
        (dir, env, m)
    }

    struct Says(u16, Value);
    #[async_trait::async_trait(?Send)]
    impl Feed for Says {
        async fn get(&self, _url: &str, _timeout_ms: f64) -> Result<crate::host::Got, Failure> {
            Ok(crate::host::Got { status: self.0, body: self.1.to_string().into_bytes() })
        }
    }

    #[test]
    fn a_release_with_nothing_for_this_machine_isnt_one_thats_up_to_date() {
        let (dir, env, m) = place("published");
        let of = |status: u16, body: Value| crate::host::ready(component_updates(&Says(status, body), &env, &m)).map_err(|e| e.message);
        assert_eq!(of(404, Value::Null), Ok(Published::Nothing));
        let tools = |arch: &str| {
            json!({ "component": "tools", "version": "1.2.3", "platform": "linux", "arch": arch, "file": format!("XenoNet-tools-1.2.3-linux-{arch}.tar.gz"),
                "size": 4, "sha256": digest(b"abcd"), "format": 1, "dataSchema": 1, "api": crate::protocol::api_value(crate::protocol::SERVICE_API) })
        };
        assert_eq!(of(200, json!({ "format": 1, "packages": [tools("arm64")] })), Ok(Published::NotHere));
        let Ok(Published::Here(l)) = of(200, json!({ "format": 1, "packages": [tools("arm64"), tools("x64")] })) else { panic!("the x64 one is this machine's") };
        assert_eq!((l.len(), &l[0]["arch"], &l[0]["available"], &l[0]["current"]), (1, &json!("x64"), &json!(true), &Value::Null));
        assert!(of(500, Value::Null).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_download_comes_only_from_the_release_and_says_its_hash_and_size() {
        let (dir, env, m) = place("plan");
        let sha = digest(b"abcd");
        let item = |url: &str, sha: Value, size: Value| json!({ "url": url, "sha256": sha, "size": size });
        for url in [
            "https://github.example/willctl/xenonet/releases/latest/download/XenoNet-tools-1.2.3.tar.gz",
            "http://github.com/willctl/xenonet/releases/latest/download/XenoNet-tools-1.2.3.tar.gz",
            "https://github.com/someone/xenonet/releases/latest/download/XenoNet-tools-1.2.3.tar.gz",
            "https://github.com/willctl/xenonet/releases/latest/download/../XenoNet-tools-1.2.3.tar.gz",
            "https://github.com/willctl/xenonet/releases/latest/download/XenoNet-tools-1.2.3.tar.gz?to=elsewhere",
            "https://github.com/willctl/xenonet/releases/latest/download/XenoNet-tools-1.2.3.tar.gz.exe",
            "https://github.com/willctl/xenonet/releases/latest/download/xenonet.exe",
        ] {
            assert_eq!(download_plan(&item(url, json!(sha), json!(4)), &env, &m).unwrap_err().message, "Unexpected component download address.", "{url}");
        }
        assert_eq!(download_plan(&json!({ "sha256": sha, "size": 4 }), &env, &m).unwrap_err().message, "Unexpected component download address.");
        let url = format!("{AT}XenoNet-tools-1.2.3.tar.gz");
        for (sha, size) in
            [(json!("ABCD"), json!(4)), (json!(null), json!(4)), (json!(sha), json!(0)), (json!(sha), json!(1.5)), (json!(sha), json!("4")), (json!(sha), json!(MAX_PACKAGE + 1))]
        {
            assert_eq!(download_plan(&item(&url, sha.clone(), size.clone()), &env, &m).unwrap_err().message, "Invalid component download.", "{sha} {size}");
        }
        assert!(!dir.join("runtime").exists(), "nothing was made for a download refused");
        // A copy that's there already is kept only when it's whole and its own.
        let (file, have) = download_plan(&item(&url, json!(sha), json!(4)), &env, &m).unwrap();
        assert!(!have && file.ends_with(&format!("{sha}.tar.gz")));
        std::fs::write(&file, "abce").unwrap();
        assert_eq!(download_plan(&item(&url, json!(sha), json!(4)), &env, &m).unwrap(), (file.clone(), false));
        assert!(!std::path::Path::new(&file).exists(), "a bad copy is taken away");
        std::fs::write(&file, "abcd").unwrap();
        assert_eq!(download_plan(&item(&url, json!(sha), json!(4)), &env, &m).unwrap(), (file, true));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_download_is_refused_past_its_size_and_kept_only_when_its_hash_is_the_releases() {
        let (dir, _, _) = place("download");
        let file = dir.join("p.tar.gz").to_string_lossy().into_owned();
        let sha = digest(b"abcd");
        let tmps = || std::fs::read_dir(&dir).unwrap().filter(|e| e.as_ref().unwrap().file_name().to_string_lossy().ends_with(".tmp")).count();
        // More than it said.
        let mut d = Download::new(&file, 4.0, &sha).unwrap();
        d.write(b"abc").unwrap();
        assert_eq!(d.write(b"de").unwrap_err().message, "Component download exceeds its expected size.");
        d.discard();
        assert_eq!(tmps(), 0);
        // Its size, but not its bytes; or less than it said.
        for got in [&b"abce"[..], b"abc"] {
            let mut d = Download::new(&file, 4.0, &sha).unwrap();
            d.write(got).unwrap();
            assert_eq!(d.finish().unwrap_err().message, "Component download failed its hash or size check. Try again.");
            d.discard();
            assert!(!std::path::Path::new(&file).exists() && tmps() == 0);
        }
        let mut d = Download::new(&file, 4.0, &sha).unwrap();
        d.write(b"ab").unwrap();
        d.write(b"cd").unwrap();
        assert_eq!(d.finish().unwrap(), file);
        assert_eq!(std::fs::read(&file).unwrap(), b"abcd");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
