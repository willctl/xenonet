// How the ChatGPT desktop app (once the Codex app) is found and opened. It
// has no package to install here, so this reads what Codex goes by: its
// `codex app`, its `codex doctor` and its terminal's link to the app, from
// its source at the version named.
export async function probe({ versions, run }) {
  const at = `https://raw.githubusercontent.com/openai/codex/rust-v${versions["@openai/codex"]}/codex-rs`;
  const read = async (file) => {
    const out = await run("curl", ["-fsSL", "--max-time", "30", `${at}/${file}`], {});
    if (out.code !== 0) throw new Error(`reading ${file}: ${out.stderr.trim()}`);
    // The program, without its tests.
    return out.stdout.split("#[cfg(test)]\nmod tests")[0];
  };
  const [mac, windows, doctor, updates, logs, tui] = await Promise.all(
    ["cli/src/desktop_app/mac.rs", "cli/src/desktop_app/windows.rs", "cli/src/doctor/desktop/platform.rs", "cli/src/doctor/updates.rs", "cli/src/doctor/desktop.rs", "tui/src/app/history_ui.rs"].map(read),
  );
  const one = (text, pattern) => text.match(pattern)?.[1] ?? null;
  const all = (text, pattern) => [...new Set([...text.matchAll(pattern)].map((m) => m[1]))].sort();
  return {
    files: {
      "contract/desktop.json": {
        macos: {
          bundleId: one(mac, /CODEX_BUNDLE_IDENTIFIER: &str = "([^"]+)"/),
          teamId: one(mac, /OPENAI_APPLE_TEAM_IDENTIFIER: &str = "([^"]+)"/),
          bundles: (one(mac, /flat_map\(\|dir\| \[([^\]]+)\]/) ?? "").match(/[\w.]+\.app/g),
          folders: all(mac, /PathBuf::from\("(\/Applications)"\)/g).concat(/PathBuf::from\(home\)\.join\("Applications"\)/.test(mac) ? ["~/Applications"] : []),
          logs: /join\("Library\/Logs"\)\s*\.join\(identity\)/.test(logs) ? "~/Library/Logs/<bundle id>" : null,
        },
        windows: {
          package: one(doctor, /strip_prefix\("([^"]+)_"\)/),
          appId: one(windows, /AppID -Like '([^']+)'/),
          logs: one(logs, /local\.join\("([^"]+)"\)/),
        },
        thread: one(tui, /format!\("(codex:[^"]+)"\)/),
        newThread: { mac: one(mac, /format!\("(codex:[^"]+)"\)/), windows: one(windows, /format!\("(codex:[^"]+)"\)/), parameters: all(mac + windows, /append_pair\("([^"]+)"/g) },
        updates: all(updates, /"(https:\/\/(?:persistent\.oaistatic|chatgpt)\.com\/[^"]+)"/g),
      },
    },
    notes: [],
  };
}
