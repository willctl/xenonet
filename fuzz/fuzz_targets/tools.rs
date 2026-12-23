#![no_main]

// What other tools print or keep, as XenoNet reads it: gh's hosts.yml, an
// ssh config's aliases, git's config and its remotes in it, ps, lsof and netstat on
// the processes at the other end of a connection, tmux's panes, Codex's
// picks for the projects folder, a delivery selector an agent wrote, and
// the system's GPU and memory stats. The first byte picks one.

use libfuzzer_sys::fuzz_target;
use serde_json::json;
use xenonet_engine::delivery::selector::Selector;
use xenonet_engine::delivery::tmux;
use xenonet_engine::procs;
use xenonet_opencode::server as opencode;
use xenonet_state::{classify, identities};

fuzz_target!(|data: &[u8]| {
    let Some((&pick, rest)) = data.split_first() else { return };
    let text = xenonet_fuzz::text(rest);
    xenonet_fuzz::run(rest, || match pick % 6 {
        0 => {
            let _ = identities::parse_gh_hosts(&text);
            let aliases = identities::parse_ssh_aliases(&text);
            for line in text.lines() {
                let _ = identities::parse_remote(line, &aliases);
            }
            let _ = identities::parse_git_config(&text);
        }
        1 => {
            let _ = (procs::parse_texts(&text), procs::parse_cwd(&text), procs::parse_cwds(&text), procs::parse_commands(&text), procs::parse_ps(&text));
            let (local, remote) = (([127, 0, 0, 1], 47840).into(), ([127, 0, 0, 1], 51234).into());
            let _ = (procs::parse_netstat(&text, local, remote), procs::parse_netstat_windows(&text, local, remote));
        }
        2 => {
            let _ = tmux::parse_panes(&text);
            let _ = opencode::parse_ps(&text);
        }
        3 => {
            let outline = [
                json!({ "path": "labs/snippets", "xenonet": "folder", "markers": [] }),
                json!({ "path": "atlas-api", "xenonet": "repo", "markers": [] }),
                json!({ "path": "labs", "xenonet": "group" }),
            ];
            let _ = classify::parse_picks(&text, &outline);
        }
        4 => {
            if let Some(sel) = Selector::parse(&text) {
                let _ = Selector::format(Some(&sel));
            }
            let _ = Selector::is_selector(&text);
        }
        _ => {
            for line in text.lines() {
                let _ = xenonet_os::stats::parse_nvidia(line);
                let _ = xenonet_os::stats::parse_windows_gpu(line, &[("luid_0x0000_0x1234".into(), 8e9)]);
            }
            let _ = xenonet_os::stats::parse_ioreg(&text, Some(16e9));
        }
    });
});
