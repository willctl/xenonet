//! The agent instruction files: what a session of any app that opens a
//! folder later reads as the person's own words. One list, for every place
//! that holds a run back from them: the sandbox's write denials, the
//! delegation's rules, a cell's review and the check after a guarded turn.
//! Names are compared folded to lowercase.

/// Files, at any depth. A folder of one of these names counts too
/// (`.clinerules` is either).
pub const FILES: [&str; 8] = ["claude.md", "claude.local.md", "agents.md", "agents.override.md", "gemini.md", ".cursorrules", ".windsurfrules", ".clinerules"];

/// The same files as they are usually spelled, for a lookup by exact name.
pub const CANONICAL: [&str; 8] = ["CLAUDE.md", "CLAUDE.local.md", "AGENTS.md", "AGENTS.override.md", "GEMINI.md", ".cursorrules", ".windsurfrules", ".clinerules"];

/// Folders, at any depth, whose contents are instructions or rules.
pub const FOLDERS: [&str; 5] = [".cursor", ".agents", ".gemini", ".windsurf", ".zed"];

/// What is under `.github` (at the top of a project) that instructs.
pub const GITHUB: [&str; 4] = ["copilot-instructions.md", "instructions", "prompts", "agents"];

/// Whether `name` (one path component) is an instruction file or folder.
pub fn is_name(name: &str) -> bool {
    let n = name.to_lowercase();
    FILES.contains(&n.as_str()) || FOLDERS.contains(&n.as_str())
}

/// Whether a path, given as its components inside the project, is an
/// instruction file or inside an instruction folder.
pub fn is_instruction(components: &[&str]) -> bool {
    let lower: Vec<String> = components.iter().map(|c| c.to_lowercase()).collect();
    if lower.iter().any(|c| FILES.contains(&c.as_str()) || FOLDERS.contains(&c.as_str())) {
        return true;
    }
    lower.windows(2).any(|w| w[0] == ".github" && GITHUB.contains(&w[1].as_str()))
}

/// The paths a sandbox is told a guarded run may not write, as full paths
/// from `folder`: each name anywhere under it, `.github`'s instructions at
/// its top, and `.github` itself when there is none (it can't be made
/// then). `github_exists` is told, not looked for, for a folder on another
/// machine.
pub fn deny_paths(folder: &str, github_exists: bool) -> Vec<String> {
    let f = folder.trim_end_matches('/');
    let mut v: Vec<String> = CANONICAL.iter().chain(FOLDERS.iter()).map(|n| format!("{f}/**/{n}")).collect();
    for g in GITHUB {
        v.push(format!("{f}/.github/{g}"));
    }
    if !github_exists {
        v.push(format!("{f}/.github"));
    }
    v
}

/// Whether a path from `deny_paths` names a folder (so the file tools'
/// rules name its contents with `/**` too).
pub fn deny_is_folder(path: &str) -> bool {
    let last = path.rsplit('/').next().unwrap_or("").to_lowercase();
    FOLDERS.contains(&last.as_str()) || matches!(last.as_str(), ".clinerules" | "instructions" | "prompts" | "agents" | ".github")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_matched_in_any_case_and_under_github_only_at_its_names() {
        for p in [
            vec!["CLAUDE.md"],
            vec!["sub", "claude.md"],
            vec!["Agents.MD"],
            vec![".Cursor", "rules", "a.mdc"],
            vec![".github", "Copilot-Instructions.md"],
            vec![".github", "prompts", "x.md"],
            vec!["a", ".zed", "settings.json"],
        ] {
            assert!(is_instruction(&p), "{p:?}");
        }
        for p in [vec!["README.md"], vec![".github", "workflows", "ci.yml"], vec!["src", "agents_test.rs"], vec!["docs", "claude.md.txt"]] {
            assert!(!is_instruction(&p), "{p:?}");
        }
    }

    #[test]
    fn the_sandbox_paths_are_full_paths_and_name_github_only_when_it_is_absent() {
        let with = deny_paths("/w/atlas", true);
        let without = deny_paths("/w/atlas", false);
        assert!(with.iter().all(|p| p.starts_with("/w/atlas/")));
        assert!(with.contains(&"/w/atlas/**/.cursor".to_string()) && with.contains(&"/w/atlas/.github/prompts".to_string()));
        assert!(!with.contains(&"/w/atlas/.github".to_string()) && without.contains(&"/w/atlas/.github".to_string()));
    }
}
