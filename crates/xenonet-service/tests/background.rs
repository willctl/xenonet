//! Every program XenoNet starts in the background shows no window on
//! Windows (`xenolib_os::process::Background`): one started without it
//! flashes a console window each time, and the service starts git every
//! few seconds. This reads the crates' sources and names any place that
//! starts a program without it.

use std::path::Path;

/// Commands that never run on Windows, by file and what they start.
const UNIX_ONLY: [(&str, &str); 5] = [
    ("xenonet-mcp/src/process.rs", "\"ps\""),
    ("xenonet-state/src/runtime/git.rs", "xcode-select"),
    ("xenonet-state/src/runtime/live.rs", "\"security\""),
    ("xenonet-cli/src/commands/runs.rs", "\"stty\""),
    // A run that gets its sign-in on a descriptor (runs.rs, spawn_held, unix only).
    ("xenonet-service/src/compose/runtime/runs.rs", "Command::new(&how.program)"),
];

/// Programs started for you to use in your own terminal, by file and what
/// they start. They inherit the console, and CREATE_NO_WINDOW would give
/// each a console of its own with no window, so you couldn't see or type
/// into it: `xenonet diagnose --ask` runs Claude Code or Codex there, as
/// itself or through cmd.exe for an npm install's .cmd. Every other
/// program XenoNet starts still has to hide its window.
const INTERACTIVE: [(&str, &str); 2] = [("xenonet-cli/src/commands/diagnose.rs", "Command::new(\"cmd.exe\")"), ("xenonet-cli/src/commands/diagnose.rs", "Command::new(&bin)")];

#[test]
fn background_commands_in_the_app_hide_their_windows() {
    let crates = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    let exceptions = [UNIX_ONLY.as_slice(), INTERACTIVE.as_slice()].concat();
    let bare = xenolib_os::testing::visible_commands(crates, &exceptions).unwrap();
    assert!(bare.is_empty(), "background commands need no_window: {bare:?}");
}

#[test]
fn the_programs_started_for_your_terminal_keep_its_console() {
    const HIDES: [&str; 4] = ["no_window", "NO_WINDOW", "0x0800_0000", "hide_window"];
    let crates = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    for (file, what) in INTERACTIVE {
        let text = std::fs::read_to_string(crates.join(file)).unwrap();
        let lines: Vec<&str> = text.lines().collect();
        let at = lines.iter().position(|l| l.contains(what)).unwrap_or_else(|| panic!("{file} no longer starts {what}; take it out of INTERACTIVE"));
        // The command's own setup: up to the end of its block.
        let own: Vec<&str> = lines[at..].iter().take_while(|l| !l.trim_start().starts_with('}')).copied().collect();
        assert!(!own.iter().any(|l| HIDES.iter().any(|h| l.contains(h))), "{file}: {what} inherits the console, so it mustn't hide its window:\n{}", own.join("\n"));
    }
}
