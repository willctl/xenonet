//! Which models the curator and Ask use, and which ones the person's accounts offer.
//!
//! The choice: the window (or `xenolith models`) writes .curator/settings.json "models"
//! (settings::set_model); what it leaves out comes from config.json, then the defaults: Claude
//! Sonnet, or Codex's when only Codex can run (agents::default_harness), with medium reasoning for
//! the curator; for Ask the curator's model with low reasoning. Both read it before each run, so a
//! change needs no restart.
//!
//! The offer: Claude Code lists the account's models when asked (Agents::claude_models), and Codex keeps
//! its list in models_cache.json in its CODEX_HOME. The curator, which runs as the person, copies
//! the useful part of both into the folder (.curator/models.json), so the service (another account
//! on Windows) can show them and check a choice against them.

use crate::agents::{self, Agents, HARNESSES, Harness};
use crate::askworker::AskCfg;
use crate::curator::CuratorCfg;
use crate::text::{local_iso, now, now_ms, parse_ms};
use crate::wiki::{atomic_write, read_if_exists};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

/// Claude Code is asked for its list this often.
const CLAUDE_LIST_LASTS_MS: i64 = 12 * 3_600_000;

fn published_file(root: &Path) -> PathBuf {
    root.join(".curator").join("models.json")
}

/// Codex's model list, trimmed to what the window needs, most useful first: slug, display name,
/// description, default and supported reasoning efforts, and whether Codex lists it in its picker.
pub fn from_codex_cache(codex_home: &Path) -> Option<Value> {
    let text = read_if_exists(&codex_home.join("models_cache.json")).ok().flatten()?;
    let v: Value = serde_json::from_str(&text).ok()?;
    let mut models: Vec<(i64, Value)> = v["models"]
        .as_array()?
        .iter()
        .filter_map(|m| {
            let slug = m["slug"].as_str().filter(|s| crate::settings::valid_model(s))?;
            let efforts: Vec<&str> =
                m["supported_reasoning_levels"].as_array().into_iter().flatten().filter_map(|l| l["effort"].as_str().or(l.as_str())).filter(|e| crate::settings::valid_effort(e)).collect();
            Some((
                m["priority"].as_i64().unwrap_or(i64::MAX),
                json!({
                    "slug": slug,
                    "name": m["display_name"].as_str().unwrap_or(slug),
                    "description": m["description"].as_str().unwrap_or(""),
                    "defaultEffort": m["default_reasoning_level"].as_str().filter(|e| crate::settings::valid_effort(e)),
                    "efforts": efforts,
                    "listed": m["visibility"].as_str() == Some("list"),
                }),
            ))
        })
        .collect();
    models.sort_by_key(|(p, m)| (!m["listed"].as_bool().unwrap_or(false), *p));
    Some(json!({ "fetchedAt": v["fetched_at"], "models": models.into_iter().map(|(_, m)| m).collect::<Vec<_>>() }))
}

/// Copies the accounts' model lists into the folder when they changed. Returns whether it wrote.
/// Asks Claude Code only when its list is missing or old, and it can run (`agents` has looked).
pub fn publish(root: &Path, agents: &Agents) -> bool {
    let file = published_file(root);
    let before = read_if_exists(&file).ok().flatten();
    let old: Value = before.as_deref().and_then(|t| serde_json::from_str(t).ok()).unwrap_or(Value::Null);
    let mut lists = serde_json::Map::new();
    let have = old["claude"]["fetchedAt"].as_str().and_then(parse_ms).filter(|t| *t <= now_ms() && now_ms() - t < CLAUDE_LIST_LASTS_MS);
    match have.is_none().then(|| agents.claude_models()).flatten() {
        Some(models) => {
            lists.insert("claude".into(), json!({ "fetchedAt": local_iso(&now()), "models": models }));
        }
        None if old["claude"].is_object() => {
            lists.insert("claude".into(), old["claude"].clone());
        }
        None => {}
    }
    // The curator's CODEX_HOME has a list after its first run; until then the person's own has.
    match from_codex_cache(&agents.cfg.codex_home).or_else(|| from_codex_cache(&agents.cfg.codex_user_home)) {
        Some(l) => {
            lists.insert("codex".into(), l);
        }
        None if old["codex"].is_object() => {
            lists.insert("codex".into(), old["codex"].clone());
        }
        None => {}
    }
    if lists.is_empty() {
        return false;
    }
    let text = format!("{}\n", serde_json::to_string_pretty(&Value::Object(lists)).unwrap_or_default());
    if before.as_deref() == Some(text.as_str()) {
        return false;
    }
    let _ = std::fs::create_dir_all(root.join(".curator"));
    atomic_write(&file, &text, None, None).is_ok()
}

/// The lists the curator published, re-checked (the folder is untrusted) and put together, each
/// model with its program: {fetchedAt: {claude, codex}, models}. None until there is one.
pub fn published(root: &Path) -> Option<Value> {
    let v: Value = serde_json::from_str(&read_if_exists(&published_file(root)).ok().flatten()?).ok()?;
    let mut all: Vec<Value> = vec![];
    let mut fetched = serde_json::Map::new();
    for h in HARNESSES {
        let l = &v[h.as_str()];
        let models = l["models"].as_array().into_iter().flatten().filter(|m| m["slug"].as_str().is_some_and(|s| crate::settings::valid_model(s) && Harness::of_model(s) == h));
        let before = all.len();
        all.extend(models.map(|m| {
            json!({
                "slug": m["slug"],
                "harness": h.as_str(),
                "alias": m["alias"].as_str().filter(|a| crate::settings::valid_model(a)),
                "name": m["name"].as_str().unwrap_or_default(),
                "description": m["description"].as_str().unwrap_or_default(),
                "defaultEffort": m["defaultEffort"].as_str().filter(|e| crate::settings::valid_effort(e)),
                "efforts": m["efforts"].as_array().into_iter().flatten().filter_map(Value::as_str).filter(|e| crate::settings::valid_effort(e)).collect::<Vec<_>>(),
                "listed": m["listed"].as_bool().unwrap_or(false),
            })
        }));
        if all.len() > before {
            fetched.insert(h.as_str().into(), json!(l["fetchedAt"].as_str()));
        }
    }
    (!all.is_empty()).then(|| json!({ "fetchedAt": fetched, "models": all }))
}

/// The list of the program that runs `model`, when it is known.
fn list_for<'a>(model: &str, available: Option<&'a Value>) -> Option<Vec<&'a Value>> {
    let h = Harness::of_model(model).as_str();
    let l: Vec<&Value> = available?["models"].as_array()?.iter().filter(|m| m["harness"] == h).collect();
    (!l.is_empty()).then_some(l)
}

fn efforts(m: &Value) -> Vec<&str> {
    m["efforts"].as_array().into_iter().flatten().filter_map(Value::as_str).collect()
}

fn named<'a>(list: &[&'a Value], model: &str) -> Option<&'a Value> {
    list.iter().find(|m| m["slug"] == model || m["alias"] == model).copied()
}

/// What is wrong with a role's model for this account, in words: not in its list, or a reasoning
/// effort the model does not offer. Nothing when the list is not known yet.
pub fn problems(who: &str, model: &str, effort: &str, available: Option<&Value>) -> Vec<String> {
    let Some(list) = list_for(model, available) else { return vec![] };
    let Some(m) = named(&list, model) else {
        return vec![format!("{who}'s model {model} is not in this {} account's model list; choose another (window > Status > Models)", Harness::of_model(model).account())];
    };
    let efforts = efforts(m);
    if !efforts.is_empty() && !efforts.contains(&effort) {
        return vec![format!("{who}'s model {model} does not offer {effort} reasoning (it offers {}); choose another (window > Status > Models)", efforts.join(", "))];
    }
    vec![]
}

/// Why a new choice for a role should not be saved, checked against the account's list when it is
/// known: a model it does not offer, or a reasoning effort the model (the new one, or the one the
/// role keeps) does not offer. None: fine.
pub fn refusal(model: Option<&str>, effort: Option<&str>, current_model: &str, available: Option<&Value>) -> Option<String> {
    let slug = model.unwrap_or(current_model);
    let list = list_for(slug, available)?;
    let Some(m) = named(&list, slug) else {
        let offered: Vec<&str> = list.iter().filter(|m| m["listed"] == true).filter_map(|m| m["slug"].as_str()).collect();
        return model.map(|m| format!("{m} is not in this {} account's model list ({})", Harness::of_model(m).account(), offered.join(", ")));
    };
    let efforts = efforts(m);
    effort.filter(|e| !efforts.is_empty() && !efforts.contains(e)).map(|e| format!("{slug} does not offer {e} reasoning (it offers {})", efforts.join(", ")))
}

/// The models as /status and the window show them: each role's model, program and reasoning effort
/// in use, what was chosen (`choice`; empty fields are the defaults), the defaults, the programs
/// (`agents`), the accounts' lists, and what is wrong.
pub fn overview(root: &Path, config: &Value) -> Value {
    let curator = CuratorCfg::from_config(config, &crate::paths::AppPaths::current(), Some(root));
    overview_of(root, config, &curator)
}

/// `overview` with the curator's settings already read (and its programs perhaps looked at).
pub fn overview_of(root: &Path, config: &Value, curator: &CuratorCfg) -> Value {
    let ask = AskCfg::from_config(config, curator);
    let (c, a) = (curator.with_choice(root), ask.with_choice(root));
    let available = published(root);
    let mut wrong = problems("the curator", &c.model, &c.reasoning_effort, available.as_ref());
    wrong.extend(problems("Ask", &a.model, &a.reasoning_effort, available.as_ref()));
    let role = |model: &str, effort: &str, role: &str| {
        let choice = crate::settings::model_choice(root, role);
        json!({ "model": model, "harness": Harness::of_model(model).as_str(), "reasoningEffort": effort, "choice": { "model": choice.model, "reasoningEffort": choice.reasoning_effort } })
    };
    json!({
        "curator": role(&c.model, &c.reasoning_effort, "curator"),
        "ask": role(&a.model, &a.reasoning_effort, "ask"),
        "defaults": {
            "curator": { "model": curator.default_model(root), "reasoningEffort": curator.reasoning_effort },
            // null: Ask uses the curator's model.
            "ask": { "model": ask.model, "reasoningEffort": ask.reasoning_effort },
        },
        "agents": agents::describe(curator.agents.known().or_else(|| agents::published(root)).as_ref()),
        "available": available,
        "problems": wrong,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codex_list_is_trimmed_published_and_checked() {
        let w = std::env::temp_dir().join(format!("xenolith-models-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&w);
        let home = w.join("codex-home");
        std::fs::create_dir_all(&home).unwrap();
        std::fs::create_dir_all(w.join("wiki")).unwrap();
        let cache = json!({
            "fetched_at": "2026-10-06T20:20:25Z", "etag": "x", "identity": { "email": "someone@example.test" },
            "models": [
                { "slug": "hidden-one", "display_name": "Hidden", "visibility": "hide", "priority": 1, "default_reasoning_level": "medium", "supported_reasoning_levels": [{ "effort": "low" }] },
                { "slug": "gpt-b", "display_name": "GPT-B", "visibility": "list", "priority": 2, "default_reasoning_level": "medium", "supported_reasoning_levels": [{ "effort": "low" }, { "effort": "medium" }] },
                { "slug": "gpt-a", "display_name": "GPT-A", "description": "Workhorse", "visibility": "list", "priority": 1, "default_reasoning_level": "low", "supported_reasoning_levels": [{ "effort": "low" }, { "effort": "medium" }, { "effort": "high" }] },
                { "slug": "bad slug\"", "visibility": "list", "priority": 0 },
            ]
        });
        std::fs::write(home.join("models_cache.json"), cache.to_string()).unwrap();
        let wiki = w.join("wiki");
        let cfg = agents::AgentCfg { codex_path: "off".into(), codex_home: w.join("none-yet"), codex_user_home: home, claude_path: "off".into(), claude_config_dir: None };
        let agents = Agents::new(cfg, None);
        assert!(publish(&wiki, &agents), "the person's own list, until the curator's Codex has one");
        assert!(!publish(&wiki, &agents), "unchanged: not written again");
        let text = std::fs::read_to_string(wiki.join(".curator").join("models.json")).unwrap();
        assert!(!text.contains("someone@example.test"), "the account identity stays out of the wiki");
        let list = published(&wiki).unwrap();
        let slugs: Vec<&str> = list["models"].as_array().unwrap().iter().filter_map(|m| m["slug"].as_str()).collect();
        assert_eq!(slugs, ["gpt-a", "gpt-b", "hidden-one"], "listed first, by priority; a bad slug is dropped");
        assert_eq!(list["models"][0]["efforts"], json!(["low", "medium", "high"]));
        assert!(problems("the curator", "gpt-a", "high", Some(&list)).is_empty());
        assert!(problems("the curator", "gpt-z", "low", Some(&list))[0].contains("not in this ChatGPT account's model list"));
        assert!(problems("Ask", "gpt-b", "high", Some(&list))[0].contains("does not offer high reasoning (it offers low, medium)"));
        assert!(problems("Ask", "anything", "low", None).is_empty(), "no list yet: nothing to check against");
        assert_eq!(refusal(Some("gpt-a"), Some("high"), "gpt-b", Some(&list)), None);
        assert!(refusal(Some("gpt-z"), None, "gpt-a", Some(&list)).unwrap().contains("not in this ChatGPT account's model list (gpt-a, gpt-b)"));
        assert!(refusal(None, Some("high"), "gpt-b", Some(&list)).unwrap().contains("gpt-b does not offer high reasoning"), "an effort alone is checked against the model the role keeps");
        assert_eq!(refusal(Some("gpt-z"), None, "gpt-a", None), None, "no list: any name");
        // Claude's list joins Codex's, and each model is checked against its own program's.
        assert_eq!(refusal(Some("claude-anything"), None, "gpt-a", Some(&list)), None, "Claude's list is not known yet");
        let mut both: Value = serde_json::from_str(&text).unwrap();
        both["claude"] = json!({ "fetchedAt": "2026-12-01T10:00:00Z", "models": [
            { "slug": "claude-sonnet-5-6", "alias": "sonnet", "name": "Sonnet 5.6", "efforts": ["low", "high"], "listed": true },
            { "slug": "gpt-planted", "listed": true },
        ] });
        std::fs::write(published_file(&wiki), both.to_string()).unwrap();
        let list = published(&wiki).unwrap();
        assert_eq!((list["models"][0]["slug"].as_str(), list["models"][0]["harness"].as_str()), (Some("claude-sonnet-5-6"), Some("claude")), "Claude's first");
        assert!(!list.to_string().contains("gpt-planted"), "a model under the wrong program is dropped");
        assert_eq!(refusal(Some("sonnet"), Some("low"), "gpt-a", Some(&list)), None, "an alias is the model");
        assert!(refusal(Some("claude-z"), None, "gpt-a", Some(&list)).unwrap().contains("not in this Claude account's model list (claude-sonnet-5-6)"));
        assert!(problems("the curator", "gpt-a", "high", Some(&list)).is_empty());
        let _ = std::fs::remove_dir_all(&w);
    }
}
