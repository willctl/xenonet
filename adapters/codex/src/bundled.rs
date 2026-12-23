//! The codex XenoNet runs: the ones the ChatGPT desktop app ships, and
//! which one a session is started with.

use xenonet_adapter::dirs::{CliEnv, Env, Look};
use xenonet_os::paths::{join_all, on_path};

/// The codex binaries that ship inside the ChatGPT desktop app, newest
/// first, so the protocol matches whatever is writing ~/.codex.
///
/// ```text
///   Windows: %LOCALAPPDATA%\OpenAI\Codex\bin\<hash>\codex.exe
///   macOS:   ChatGPT.app/Contents/Resources/codex (or Codex.app's), in
///            /Applications or ~/Applications
/// ```
pub fn binaries(env: &Env, platform: &str, home: &str, look: &mut dyn Look) -> Vec<String> {
    match platform {
        "win32" => {
            let local = env.local_app_data.clone().unwrap_or_else(|| join_all(&[home, "AppData", "Local"]));
            let bin = join_all(&[&local, "OpenAI", "Codex", "bin"]);
            let Ok(names) = look.readdir(&bin) else { return Vec::new() };
            let mut found: Vec<(String, f64)> = Vec::new();
            for f in names.iter().map(|d| join_all(&[&bin, d, "codex.exe"])) {
                if look.exists(&f) {
                    let m = look.mtime(&f);
                    found.push((f, m));
                }
            }
            found.sort_by(|a, b| b.1.total_cmp(&a.1));
            found.into_iter().map(|(f, _)| f).collect()
        }
        "darwin" => {
            let mine = join_all(&[home, "Applications"]);
            let mut out = Vec::new();
            for apps in ["/Applications", mine.as_str()] {
                for bundle in ["ChatGPT.app", "Codex.app"] {
                    out.push(join_all(&[apps, bundle, "Contents", "Resources", "codex"]));
                }
            }
            out.into_iter().filter(|f| look.exists(f)).collect()
        }
        _ => Vec::new(),
    }
}

/// The codex to start a session with: the one XENONET_CODEX_BIN names, then
/// the one the ChatGPT app ships, then the one on the PATH.
pub fn cli(env: &CliEnv, platform: &str, home: &str, look: &mut dyn Look, can_run: &mut dyn FnMut(&str) -> bool) -> Option<String> {
    env.codex_bin
        .clone()
        .filter(|b| !b.is_empty())
        .or_else(|| binaries(&env.dirs, platform, home, look).into_iter().next())
        .or_else(|| on_path("codex", &env.path, env.pathext.as_deref(), platform == "win32", can_run))
}

// Spelled as on a unix host; on Windows these aren't checked.
#[cfg(test)]
#[cfg(unix)]
mod tests {
    use super::*;
    use xenonet_adapter::dirs::Unreadable;

    /// Made-up files, with their mtimes.
    struct Disk(Vec<(&'static str, f64)>);

    impl Look for Disk {
        fn exists(&mut self, path: &str) -> bool {
            self.0.iter().any(|(f, _)| *f == path)
        }
        fn readdir(&mut self, path: &str) -> Result<Vec<String>, Unreadable> {
            let names: Vec<String> = self.0.iter().filter_map(|(f, _)| f.strip_prefix(path)?.strip_prefix('/')?.split('/').next()).map(str::to_string).collect();
            if names.is_empty() {
                Err(Unreadable)
            } else {
                Ok(names)
            }
        }
        fn mtime(&mut self, path: &str) -> f64 {
            self.0.iter().find(|(f, _)| *f == path).map_or(f64::NAN, |(_, m)| *m)
        }
    }

    #[test]
    fn codex_is_its_variables_then_the_chatgpt_apps_then_the_one_on_path() {
        let app = "/Applications/ChatGPT.app/Contents/Resources/codex";
        let mut disk = Disk(vec![(app, 1.0)]);
        let env = |bin: Option<&str>| CliEnv { path: "/usr/bin".into(), codex_bin: bin.map(str::to_string), ..CliEnv::default() };
        let mut on = |f: &str| f == "/usr/bin/codex";
        assert_eq!(cli(&env(Some("/c/codex")), "darwin", "/Users/me", &mut disk, &mut on).as_deref(), Some("/c/codex"));
        assert_eq!(cli(&env(Some("")), "darwin", "/Users/me", &mut disk, &mut on).as_deref(), Some(app));
        assert_eq!(cli(&env(None), "darwin", "/Users/me", &mut disk, &mut on).as_deref(), Some(app));
        assert_eq!(cli(&env(None), "linux", "/Users/me", &mut disk, &mut on).as_deref(), Some("/usr/bin/codex"));
        assert_eq!(cli(&env(None), "linux", "/Users/me", &mut disk, &mut |_| false), None);
    }

    #[test]
    fn on_windows_the_newest_of_the_apps_builds_comes_first() {
        let mut disk = Disk(vec![("/L/OpenAI/Codex/bin/aa/codex.exe", 1.0), ("/L/OpenAI/Codex/bin/bb/codex.exe", 2.0), ("/L/OpenAI/Codex/bin/cc/other.exe", 3.0)]);
        let env = Env { local_app_data: Some("/L".into()), ..Env::default() };
        assert_eq!(binaries(&env, "win32", "/Users/me", &mut disk), ["/L/OpenAI/Codex/bin/bb/codex.exe", "/L/OpenAI/Codex/bin/aa/codex.exe"]);
        assert_eq!(binaries(&env, "linux", "/Users/me", &mut disk), Vec::<String>::new());
    }
}
