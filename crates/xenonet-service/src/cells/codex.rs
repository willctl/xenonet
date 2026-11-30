//! A Codex run in a cell: the second app a prepared cell holds. Like Claude
//! Code's (`claude.rs`) it begins from the prepared cell and signs in through
//! a root-owned wrapper; what is Codex's is here: its API key's wrapper, the
//! two TOML files in `/etc/codex`, the folders Codex's own home needs, and how
//! its output ends a run.

use super::wrapper;
use adytum::Kind;
use xenonet_adapter::delivery::{toml_text, CellSettingsPlan};
use xenonet_engine::confine::ConfineError;

/// The Codex release a prepared cell installs. Bumped on purpose, with the
/// digests from the release's own asset list
/// (`gh api repos/openai/codex/releases/tags/rust-v<version>`), never
/// fetched with the download; nothing updates it.
pub struct Pin {
    pub version: &'static str,
    pub aarch64_sha256: &'static str,
    pub x86_64_sha256: &'static str,
}

pub const PIN: Pin = Pin {
    version: "0.171.0",
    aarch64_sha256: "bcf50b836385e51bd2976ab2bbe92b1b08a1cbe37712eb8dbe378aa78d24871c",
    x86_64_sha256: "01baa2e47809f8597be5b2f8abd4e4dfe3fb5bcb6e504c2fbaaad97056c15e8d",
};

/// The cell's CPU, as Codex's release names it.
pub fn arch_of(kind: &Kind) -> Result<&'static str, ConfineError> {
    match kind {
        Kind::Lima(options) => Ok(match options.image.arch {
            adytum::Arch::Aarch64 => "aarch64",
            adytum::Arch::X86_64 => "x86_64",
        }),
        _ => Err(ConfineError::Host("Codex is installed only in a Lima cell".into())),
    }
}

impl Pin {
    /// The digest of the release asset for `arch`.
    pub fn sha256(&self, arch: &str) -> &'static str {
        if arch == "aarch64" {
            self.aarch64_sha256
        } else {
            self.x86_64_sha256
        }
    }

    /// Where the release asset is downloaded from.
    pub fn url(&self, arch: &str) -> String {
        format!("https://github.com/openai/codex/releases/download/rust-v{}/codex-{arch}-unknown-linux-musl.tar.gz", self.version)
    }
}

/// The two files a run's Codex reads as its system layer, root-owned in
/// `/etc/codex`: the settings and the requirements, as TOML.
pub(super) fn config_files(plan: &CellSettingsPlan<'_>) -> Result<Vec<(&'static str, String)>, ConfineError> {
    let ways = xenonet_engine::delivery::apps::of("codex")
        .and_then(|w| w.sandbox)
        .and_then(|s| s.cell)
        .ok_or_else(|| ConfineError::Host("codex has no settings for a run in a cell".into()))?;
    let requirements = ways.requirements.ok_or_else(|| ConfineError::Host("codex has no requirements for a run in a cell".into()))?;
    Ok(vec![(wrapper::CODEX_CONFIG_PATH, toml_text(&(ways.settings)(plan))), (wrapper::CODEX_REQUIREMENTS_PATH, toml_text(&requirements(plan)))])
}

#[cfg(test)]
mod tests {
    use super::*;
    use xenonet_engine::confine::{CELL_HOME, CELL_PATH};

    #[test]
    fn the_pin_is_a_version_and_a_64_hex_digest_for_each_cpu_and_the_url_names_the_release() {
        for d in [PIN.aarch64_sha256, PIN.x86_64_sha256] {
            assert!(d.len() == 64 && d.chars().all(|c| matches!(c, '0'..='9' | 'a'..='f')), "{d}");
        }
        assert_ne!(PIN.aarch64_sha256, PIN.x86_64_sha256);
        assert_eq!(PIN.sha256("aarch64"), PIN.aarch64_sha256);
        assert_eq!(PIN.sha256("x86_64"), PIN.x86_64_sha256);
        assert_eq!(PIN.url("x86_64"), "https://github.com/openai/codex/releases/download/rust-v0.171.0/codex-x86_64-unknown-linux-musl.tar.gz");
    }

    #[test]
    fn the_config_files_are_root_owned_system_layer_paths_and_toml() {
        let plan = CellSettingsPlan { folder: "/tmp/xn-in/atlas", home: CELL_HOME, temp: wrapper::GUEST_TEMP, domains: &[], git_is_folder: true, path: CELL_PATH };
        let files = config_files(&plan).expect("files");
        assert_eq!(files.iter().map(|(p, _)| *p).collect::<Vec<_>>(), ["/etc/codex/config.toml", "/etc/codex/requirements.toml"]);
        assert!(files[0].1.contains("cli_auth_credentials_store = \"ephemeral\"") && files[1].1.contains("allow_managed_hooks_only = true"));
        assert!(!files[0].1.contains("atlas"), "nothing of the project is in what holds the run");
    }
}
