//! The files of a project that hold secrets by habit, which a run for
//! someone else isn't given: a run's last words go back to whoever asked,
//! so a token it can read is a token it can pass on. One list, for the
//! vendor sandbox's read denials and what a cell's copy leaves out.

/// Names, at any depth; `*` stands for the rest of a name. A tracked file
/// that matches (a project's own `.npmrc`) is held back too, since its name
/// can't say whether it holds a token.
pub const FILES: [&str; 5] = [".env", ".env.*", ".envrc", ".npmrc", ".pypirc"];

/// The paths a sandbox is told a run for others may not read, as full paths
/// from `folder`: a pattern that isn't one is ignored on macOS.
pub fn deny_paths(folder: &str) -> Vec<String> {
    let f = folder.trim_end_matches('/');
    FILES.iter().map(|n| format!("{f}/**/{n}")).collect()
}

/// The templates of `.env` that projects track, which name the variables and
/// hold no values.
pub const TEMPLATES: [&str; 4] = [".env.example", ".env.sample", ".env.template", ".env.dist"];

/// The templates' paths under `folder`, for a sandbox to let through what
/// `deny_paths` holds back.
pub fn template_paths(folder: &str) -> Vec<String> {
    let f = folder.trim_end_matches('/');
    TEMPLATES.iter().map(|n| format!("{f}/**/{n}")).collect()
}
