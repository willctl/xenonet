//! What needs the person's attention, each with the ways out of it: /status says it, the window
//! shows it with buttons, the tray as menu items, and `xenolith status` with a command to run. One
//! list for all three, so a problem never shows up somewhere without its fix.

use crate::agents::{self, Harness, States, Trouble};
use serde_json::{Value, json};

pub struct Item {
    /// What kind of problem it is, for the window and the tray.
    pub id: &'static str,
    /// The problem in a phrase (/status `reasons` has the same).
    pub text: String,
    /// What a button does and says, the best way out first: {do, label, …}. `do` is one of
    ///   model  use `model` for `role` (POST /api/models)
    ///   copy   put `text` on the clipboard (a command, for a terminal)
    ///   look   look at the agents again (POST /api/agents)
    ///   retry  give failed notes another round (POST /api/curator)
    ///   resume resume the curator (POST /api/curator)
    ///   go     open `to` in the window
    pub fixes: Vec<Value>,
    /// The way out in a terminal.
    pub command: Option<String>,
}

impl Item {
    pub fn new(id: &'static str, text: impl Into<String>) -> Item {
        Item { id, text: text.into(), fixes: vec![], command: None }
    }

    pub fn fix(mut self, fix: Value) -> Item {
        self.fixes.push(fix);
        self
    }

    pub fn command(mut self, command: impl Into<String>) -> Item {
        self.command = Some(command.into());
        self
    }

    /// The command, and a button that copies it.
    pub fn copy(self, label: &str, command: impl Into<String>) -> Item {
        let command = command.into();
        self.fix(json!({ "do": "copy", "label": label, "text": command })).command(command)
    }

    pub fn to_json(&self) -> Value {
        json!({ "id": self.id, "text": self.text, "fixes": self.fixes, "command": self.command })
    }
}

pub fn go(label: &str, to: &str) -> Value {
    json!({ "do": "go", "label": label, "to": to })
}

pub fn choose_model() -> Value {
    go("Choose a model", "#/status/models")
}

/// How to start a curator that is not running.
pub fn start_curator() -> Item {
    let item = Item::new("curator-stopped", "curator is not running");
    if cfg!(target_os = "macos") {
        item.copy("Copy the command that starts it", "launchctl kickstart -k gui/$(id -u)/dev.xenolith.curator")
    } else if cfg!(windows) {
        Item { text: "curator is not running: start Xenolith from the Start menu".into(), ..item }
    } else {
        item.copy("Copy the command that starts it", "systemctl --user restart xenolith-curator.service")
    }
}

fn use_instead(role: &str, h: Harness) -> Value {
    json!({ "do": "model", "label": format!("Use {} ({})", h.name(), h.default_model()), "role": role, "model": h.default_model() })
}

/// The agents the curator and Ask need and can't use. `models`: models::overview. `waiting`: how
/// many notes the curator has to file.
///
/// A default never ends up here while either program can run, since it goes to the one that can. So
/// this is a choice the person made, whose program they are asked about rather than swapped for the
/// other company's, or a computer where neither can run.
pub fn agents(states: &States, models: &Value, waiting: i64) -> Vec<Item> {
    let harness = |role: &str| Harness::parse(models[role]["harness"].as_str().unwrap_or_default()).unwrap_or(Harness::Claude);
    let (curator, ask) = (harness("curator"), harness("ask"));
    let mut roles = vec![("curator", if curator == ask { "the curator and Ask" } else { "the curator" }, curator)];
    if ask != curator {
        roles.push(("ask", "Ask", ask));
    }
    roles.into_iter().filter_map(|(role, who, h)| item(states, role, who, h, if role == "curator" { waiting } else { 0 })).collect()
}

fn item(states: &States, role: &str, who: &str, h: Harness, waiting: i64) -> Option<Item> {
    let trouble = agents::state(states, h).trouble?;
    let other = h.other();
    let other_ready = agents::state(states, other).ready();
    let are = if who.contains(" and ") { "are" } else { "is" };
    let mut text = match trouble {
        Trouble::SignedOut => format!("{who} {are} signed out of {}", h.account()),
        Trouble::Refused => format!("{who} {are} signed out of {}: its sign-in was refused", h.account()),
        t @ (Trouble::Missing | Trouble::Off) => format!("{who} can't run: {}", t.describe(h)),
    };
    if waiting > 0 {
        text.push_str(&format!(" ({waiting} note(s) waiting)"));
    }
    let mut item = Item::new(if role == "ask" { "ask-agent" } else { "agent" }, text);
    if other_ready {
        item = item.fix(use_instead(role, other));
    }
    item = match trouble {
        Trouble::SignedOut | Trouble::Refused => item.copy("Copy the sign-in command", format!("{} sign-in {}", agents::xenolith(), h.as_str())),
        Trouble::Missing | Trouble::Off if other_ready => item.command(format!("{} models set {role} {}", agents::xenolith(), other.default_model())),
        Trouble::Missing | Trouble::Off if agents::state(states, other).trouble != Some(Trouble::Missing) => {
            item.copy("Copy the sign-in command", format!("{} sign-in {}", agents::xenolith(), other.as_str()))
        }
        _ => item.copy("Copy the command that installs Claude Code", "npm install -g @anthropic-ai/claude-code"),
    };
    Some(item.fix(choose_model()).fix(json!({ "do": "look", "label": "Check again" })))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agents::AgentState;

    fn st(t: Option<Trouble>) -> AgentState {
        AgentState { trouble: t, ..Default::default() }
    }

    fn models(curator: &str, ask: &str) -> Value {
        json!({ "curator": { "harness": curator }, "ask": { "harness": ask } })
    }

    fn dos(i: &Item) -> Vec<&str> {
        i.fixes.iter().filter_map(|f| f["do"].as_str()).collect()
    }

    #[test]
    fn a_signed_out_agent_offers_the_other_one_and_the_sign_in() {
        let states = [st(Some(Trouble::Refused)), st(None)];
        let l = agents(&states, &models("claude", "claude"), 3);
        assert_eq!(l.len(), 1, "both roles, one problem");
        assert_eq!(l[0].text, "the curator and Ask are signed out of Claude: its sign-in was refused (3 note(s) waiting)");
        assert_eq!(dos(&l[0]), ["model", "copy", "go", "look"]);
        assert_eq!((l[0].fixes[0]["role"].as_str(), l[0].fixes[0]["model"].as_str()), (Some("curator"), Some("gpt-6.1-sol")));
        assert_eq!(l[0].command, Some(format!("{} sign-in claude", agents::xenolith())));
        assert!(agents(&states, &models("codex", "codex"), 3).is_empty());
        let l = agents(&states, &models("codex", "claude"), 3);
        assert_eq!((l.len(), l[0].id, l[0].fixes[0]["role"].as_str()), (1, "ask-agent", Some("ask")));
    }

    #[test]
    fn with_no_agent_at_all_it_says_how_to_get_one() {
        let l = agents(&[st(Some(Trouble::Missing)), st(Some(Trouble::Missing))], &models("claude", "claude"), 0);
        assert!(l[0].text.contains("Claude Code is not installed"), "{}", l[0].text);
        assert!(l[0].command.as_deref().unwrap().contains("claude-code"));
        let l = agents(&[st(Some(Trouble::Off)), st(Some(Trouble::SignedOut))], &models("claude", "claude"), 0);
        assert_eq!(l[0].command, Some(format!("{} sign-in codex", agents::xenolith())));
    }
}
