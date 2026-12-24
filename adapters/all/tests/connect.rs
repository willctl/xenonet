//! Connect through every adapter in place: the registry's apps that have
//! connect, each through the format its adapter brings.

use serde_json::json;
use xenonet_adapter::connect::{join, Connect, FakeMachine, Instance, Options};

fn options(port: f64) -> Options {
    Options {
        port,
        bin: "/x/xenonet".into(),
        home: "/h".into(),
        platform: "darwin".into(),
        instances: vec![Instance { id: "installed".into(), name: "XenoNet".into(), port: 47840.0 }, Instance { id: "dev".into(), name: "XenoNet Dev".into(), port: 47842.0 }],
        ..Options::default()
    }
}

#[test]
fn the_adapters_connect_claude_code_codex_and_grok_build_through_their_formats() {
    xenonet_platforms::install();
    let c = Connect::new(options(47840.0));
    assert_eq!(c.ids(), ["claude", "codex", "grok"]);
    assert_eq!(c.names(), &("xenonet".to_string(), "xenonet-console".to_string()));
    let mut m = FakeMachine::default();
    let preview = c.preview(&mut m);
    assert_eq!(preview["port"], json!(47840));
    assert_eq!(preview["demo"], json!(false));
    assert_eq!(preview["apps"].as_array().map(Vec::len), Some(3));
    // Connecting every app leaves out those that aren't here.
    assert_eq!(c.installed_ids(&mut m), Vec::<String>::new());
    m.clis.push("claude".into());
    assert_eq!(c.installed_ids(&mut m), ["claude"]);
    assert_eq!(c.preview(&mut m)["apps"][1]["installed"], json!(false));
    let demo = Connect::new(Options { demo: true, ..options(47840.0) });
    assert_eq!(demo.apply(&mut m, &[]).unwrap_err().message, "this is the demo, so connect Claude Code, Codex and Grok Build from XenoNet, with your own sessions");
}

#[test]
fn one_apps_broken_settings_dont_stop_the_others() {
    xenonet_platforms::install();
    let c = Connect::new(options(47840.0));
    let mut m = FakeMachine { clis: vec!["claude".into(), "codex".into(), "grok".into()], ..FakeMachine::default() };
    let all = c.ids();
    c.apply(&mut m, &all).unwrap();
    m.files.insert("/h/.claude/settings.json".into(), "{ not json".into());
    let file = join(&join("~", ".claude"), "settings.json"); // with \ on Windows
    let why = format!("{file} isn't valid JSON (line 1, column 3), so XenoNet leaves it alone");
    // The preview says so of that app, and still shows the others.
    let preview = c.preview(&mut m);
    assert_eq!((&preview["apps"][0]["changes"], &preview["apps"][0]["broken"]), (&json!([]), &json!([why])));
    assert_eq!(preview["apps"][1]["changes"][1]["state"], json!("present"));
    // Connecting does the others, and names the one it couldn't.
    m.files.remove("/h/.codex/hooks.json");
    assert_eq!(c.apply(&mut m, &all).unwrap_err().message, format!("Claude Code: {why}. The rest is done"));
    assert!(m.files["/h/.codex/hooks.json"].contains("hook codex"));
    // So does disconnecting, which takes that app's server out too.
    m.asked.clear();
    assert_eq!(c.remove(&mut m, &c.ids()).unwrap_err().message, format!("Claude Code: {why}. The rest is done"));
    assert!(!m.files["/h/.codex/hooks.json"].contains("hook codex"));
    assert!(!m.files.contains_key("/h/.grok/hooks/xenonet.json"));
    assert!(m.asked.iter().any(|a| a == "/bin/claude mcp remove xenonet --scope user"), "{:?}", m.asked);
}

#[test]
fn a_named_folder_connects_through_the_apps_command_with_its_folder_set() {
    xenonet_platforms::install();
    let roots = vec![("claude".to_string(), "/h/.claude-work".to_string()), ("codex".to_string(), "/h/.codex-work".to_string())];
    let c = Connect::new(Options { roots, ..options(47840.0) });
    let mut m = FakeMachine { clis: vec!["claude".into(), "codex".into()], ..FakeMachine::default() };
    let before = c.preview(&mut m);
    let root = &before["roots"][0];
    assert_eq!((&root["app"], &root["root"], &root["entry"]["name"]), (&json!("claude"), &json!("/h/.claude-work"), &json!("Claude Code in ~/.claude-work")));
    assert_eq!((&root["entry"]["changes"][0]["state"], &root["entry"]["changes"][1]["state"]), (&json!("missing"), &json!("missing")));
    assert!(m.asked.contains(&"CODEX_HOME=/h/.codex-work /bin/codex mcp get xenonet --json".to_string()), "{:?}", m.asked);

    m.asked.clear();
    c.apply(&mut m, &["claude".to_string(), "codex".to_string()]).unwrap();
    // The app's own folder is asked with nothing set.
    for ask in ["/bin/claude mcp add-json", "CLAUDE_CONFIG_DIR=/h/.claude-work /bin/claude mcp add-json", "/bin/codex mcp add", "CODEX_HOME=/h/.codex-work /bin/codex mcp add"] {
        assert_eq!(m.asked.iter().filter(|a| a.starts_with(ask)).count(), 1, "{ask}: {:?}", m.asked);
    }
    for file in ["/h/.claude/settings.json", "/h/.claude-work/settings.json", "/h/.codex/hooks.json", "/h/.codex-work/hooks.json"] {
        assert!(m.files[file].contains("SessionStart"), "{file}");
    }
    // Its server is read from the folder's own .claude.json.
    let server = json!({ "mcpServers": { "xenonet": { "type": "stdio", "command": "/x/xenonet", "args": ["mcp"], "env": { "XENONET_PORT": "47840" } } } });
    m.files.insert("/h/.claude-work/.claude.json".into(), server.to_string());
    let after = c.preview(&mut m);
    assert_eq!((&after["roots"][0]["entry"]["changes"][0]["state"], &after["apps"][0]["changes"][0]["state"]), (&json!("present"), &json!("missing")));

    // One folder alone, taken away: its hooks and its server, and nothing
    // of the app's own folder.
    m.asked.clear();
    let one = Connect::in_root(&options(47840.0), "claude", "/h/.claude-work").unwrap();
    // The made-up command leaves the server there, so taking it out says so.
    let still = "Claude Code in ~/.claude-work: the xenonet MCP server is still in its settings";
    assert_eq!(one.remove(&mut m, &one.ids()).unwrap_err().message, still);
    m.clis.clear();
    assert_eq!(one.remove(&mut m, &one.ids()).unwrap_err().message, format!("{still}: XenoNet can't find the claude command, which takes it out"));
    m.clis = vec!["claude".into(), "codex".into()];
    m.files.remove("/h/.claude-work/.claude.json");
    assert!(!m.files["/h/.claude-work/settings.json"].contains("SessionStart"));
    assert!(m.files["/h/.claude/settings.json"].contains("SessionStart"));
    let removed: Vec<&String> = m.asked.iter().filter(|a| a.contains("mcp remove")).collect();
    assert_eq!(removed, ["CLAUDE_CONFIG_DIR=/h/.claude-work /bin/claude mcp remove xenonet --scope user"]);
    // And disconnecting takes the rest out, in every folder.
    c.remove(&mut m, &c.ids()).unwrap();
    assert!(!m.files["/h/.codex-work/hooks.json"].contains("SessionStart"));
    assert!(m.asked.contains(&"CODEX_HOME=/h/.codex-work /bin/codex mcp remove xenonet".to_string()));
    assert!(Connect::in_root(&options(47840.0), "hermes", "/x").is_none(), "connect doesn't go through it");
}

#[test]
fn a_named_folder_thats_gone_isnt_made_again_by_taking_it_away() {
    xenonet_platforms::install();
    let mut m = FakeMachine { clis: vec!["claude".into()], ..FakeMachine::default() };
    let one = Connect::in_root(&options(47840.0), "claude", "/h/.claude-work").unwrap();
    one.remove(&mut m, &one.ids()).unwrap();
    assert!(m.asked.iter().all(|a| !a.contains("mcp remove")), "{:?}", m.asked);
}

#[test]
fn disconnecting_one_app_leaves_the_others_as_they_are() {
    xenonet_platforms::install();
    let roots = vec![("codex".to_string(), "/h/.codex-work".to_string())];
    let c = Connect::new(Options { roots, ..options(47840.0) });
    let mut m = FakeMachine { clis: vec!["claude".into(), "codex".into()], ..FakeMachine::default() };
    c.apply(&mut m, &c.ids()).unwrap();
    let claude = m.files["/h/.claude/settings.json"].clone();
    m.asked.clear();
    c.remove(&mut m, &["codex".to_string()]).unwrap();
    assert_eq!(m.files["/h/.claude/settings.json"], claude);
    assert!(m.files.contains_key("/h/.grok/hooks/xenonet.json"));
    assert!(m.asked.iter().all(|a| !a.contains("claude mcp remove")), "{:?}", m.asked);
    // Codex's own folder, and the one named for it.
    for file in ["/h/.codex/hooks.json", "/h/.codex-work/hooks.json"] {
        assert!(!m.files[file].contains("hook codex"), "{file}");
    }
}
