//! The tray's settings: xenolith-tray.ini next to the program (written by the installer), or
//! `--config <file>`. Keys are case-insensitive; `#` and `;` start comments.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug)]
pub struct Config {
    /// The xenolith-service program, which runs the curator and is the Windows service (ini key
    /// serviceExe). Without the key: beside `agent` (an older installer's ini), else beside this one.
    pub service_exe: PathBuf,
    pub wiki_dir: PathBuf,
    pub log_dir: PathBuf,
    pub icon_dir: PathBuf,
    /// The window's own WebView2 / WebKit data folder.
    pub webview_dir: PathBuf,
    /// What the tray announced (status::Announced), next to the ini unless the ini says statefile=.
    pub state_file: PathBuf,
    pub port: u16,
    /// Windows service name; on macOS the launchd label; on Linux the systemd user unit.
    pub service: String,
    /// Names the single-instance lock (tests use their own).
    pub instance: String,
    pub host_curator: bool,
    pub show_icon: bool,
    /// Open the window on request (tests turn it off and check the log instead).
    pub window: bool,
    #[cfg_attr(not(windows), allow(dead_code))]
    pub run_key: String,
    #[cfg_attr(not(windows), allow(dead_code))]
    pub run_value: String,
    #[cfg_attr(all(unix, not(target_os = "macos")), allow(dead_code))]
    pub task: String,
    #[cfg_attr(not(windows), allow(dead_code))]
    pub task_xml: PathBuf,
    pub autostart_check_seconds: u64,
    pub file: PathBuf,
}

pub const DEFAULT_RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";

impl Config {
    pub fn status_url_path(&self) -> &'static str {
        "/status"
    }
    pub fn mcp_url(&self) -> String {
        format!("http://127.0.0.1:{}/mcp", self.port)
    }
    pub fn ui_url(&self) -> String {
        format!("http://127.0.0.1:{}/ui/", self.port)
    }
    pub fn paused_flag(&self) -> PathBuf {
        self.wiki_dir.join(".curator").join("paused")
    }

    pub fn load(path: &Path) -> Result<Config, String> {
        let text = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
        let mut d: HashMap<String, String> = HashMap::new();
        for raw in text.trim_start_matches('\u{feff}').lines() {
            let line = raw.trim();
            if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
                continue;
            }
            if let Some((k, v)) = line.split_once('=')
                && !k.trim().is_empty()
            {
                d.insert(k.trim().to_ascii_lowercase(), v.trim().to_string());
            }
        }
        for k in ["wikidir", "logdir", "icons", "port"] {
            if !d.contains_key(k) {
                return Err(format!("missing key '{k}'"));
            }
        }
        let dir = std::fs::canonicalize(path).ok().and_then(|p| p.parent().map(Path::to_path_buf)).unwrap_or_else(|| PathBuf::from("."));
        let exe_dir = std::env::current_exe().ok().and_then(|p| p.parent().map(Path::to_path_buf)).unwrap_or_else(|| dir.clone());
        let service_name = if cfg!(windows) { "xenolith-service.exe" } else { "xenolith-service" };
        let service_exe =
            d.get("serviceexe").map(PathBuf::from).or_else(|| d.get("agent").and_then(|a| Path::new(a).parent()).map(|dir| dir.join(service_name))).unwrap_or_else(|| exe_dir.join(service_name));
        let on = |k: &str, default: bool| d.get(k).map(|v| v != "0" && !v.eq_ignore_ascii_case("off") && !v.eq_ignore_ascii_case("false")).unwrap_or(default);
        let log_dir = PathBuf::from(&d["logdir"]);
        let paths = xenolith_core::paths::AppPaths::current();
        Ok(Config {
            service_exe,
            wiki_dir: PathBuf::from(&d["wikidir"]),
            icon_dir: PathBuf::from(&d["icons"]),
            webview_dir: d.get("webviewdir").map(PathBuf::from).unwrap_or_else(|| paths.data_dir.join("tray").join("webview")),
            state_file: d.get("statefile").map(PathBuf::from).unwrap_or_else(|| dir.join("tray-state.json")),
            port: d["port"].parse().map_err(|_| format!("port: not a port number: {}", d["port"]))?,
            service: d.get("service").cloned().unwrap_or_else(|| default_service().into()),
            instance: d.get("instance").cloned().unwrap_or_else(|| "XenolithTray".into()),
            host_curator: on("curator", cfg!(windows)),
            show_icon: on("icon", true),
            window: on("window", true),
            run_key: d.get("runkey").cloned().unwrap_or_else(|| DEFAULT_RUN_KEY.into()),
            run_value: d.get("runvalue").cloned().unwrap_or_else(|| "XenolithTray".into()),
            task: d.get("task").cloned().unwrap_or_else(|| "XenolithTray".into()),
            task_xml: d.get("taskxml").map(PathBuf::from).unwrap_or_else(|| dir.join("XenolithTray.task.xml")),
            autostart_check_seconds: d.get("autostartcheckseconds").and_then(|v| v.parse::<u64>().ok()).unwrap_or(120).max(1),
            log_dir,
            file: path.to_path_buf(),
        })
    }
}

fn default_service() -> &'static str {
    if cfg!(windows) {
        "Xenolith"
    } else if cfg!(target_os = "macos") {
        "dev.xenolith.server"
    } else {
        "xenolith.service"
    }
}

/// xenolith-tray.ini next to this program, or next to the app it is in (Xenolith.app on macOS).
pub fn default_ini() -> PathBuf {
    std::env::current_exe().ok().and_then(|p| ini_beside(&p)).unwrap_or_else(|| PathBuf::from("xenolith-tray.ini"))
}

fn ini_beside(exe: &Path) -> Option<PathBuf> {
    let dir = exe.parent()?;
    let dir = if dir.ends_with("Contents/MacOS") { dir.ancestors().nth(3)? } else { dir };
    Some(dir.join("xenolith-tray.ini"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_settings_are_beside_the_program_or_the_app_it_is_in() {
        let at = |p: &str| ini_beside(Path::new(p)).unwrap();
        assert_eq!(at("/x/tray/xenolith-tray"), Path::new("/x/tray/xenolith-tray.ini"));
        assert_eq!(at("/x/tray/Xenolith.app/Contents/MacOS/xenolith-tray"), Path::new("/x/tray/xenolith-tray.ini"));
    }
}
