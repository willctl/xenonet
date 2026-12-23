//! Connect through every adapter in place: the registry's apps that have
//! connect, each through the format its adapter brings.

use serde_json::json;
use xenonet_adapter::connect::{Connect, FakeMachine, Instance, Options};

fn options(port: f64) -> Options {
    Options {
        port,
        demo: false,
        bin: "/x/xenonet".into(),
        home: "/h".into(),
        claude_config_dir: None,
        codex_home: None,
        grok_home: None,
        console_mcp: false,
        platform: "darwin".into(),
        instances: vec![Instance { id: "installed".into(), name: "XenoNet".into(), port: 47840.0 }, Instance { id: "dev".into(), name: "XenoNet Dev".into(), port: 47842.0 }],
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
    let why = "~/.claude/settings.json isn't valid JSON (line 1, column 3), so XenoNet leaves it alone";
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
    assert_eq!(c.remove(&mut m).unwrap_err().message, format!("Claude Code: {why}. The rest is done"));
    assert!(!m.files["/h/.codex/hooks.json"].contains("hook codex"));
    assert!(!m.files.contains_key("/h/.grok/hooks/xenonet.json"));
    assert!(m.asked.iter().any(|a| a == "/bin/claude mcp remove xenonet --scope user"), "{:?}", m.asked);
}
