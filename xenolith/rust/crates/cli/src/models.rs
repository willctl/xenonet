//! `xenolith models`: which models the curator and Ask use, whether the programs that run them
//! (Claude Code, Codex) can, which models each account offers, and changing them
//! (xenolith_core::models). A change applies from their next run; no restart.
//!
//!   xenolith models [--json]                                   what each one uses, and the offer
//!   xenolith models set curator|ask <model> [--effort <level>] [--force]
//!   xenolith models set curator|ask --effort <level>           keeps the model
//!   xenolith models reset curator|ask                          back to the default
//!   xenolith models check                                      have the curator look at its programs again
//!   xenolith sign-in claude|codex                              sign one in, on this terminal

use serde_json::Value;
use xenolith_core::agents::{self, Harness};
use xenolith_core::curator::CuratorCfg;
use xenolith_core::paths::{AppPaths, process_env};
use xenolith_core::{models, settings, wiki};

fn setup() -> (Value, std::path::PathBuf, CuratorCfg) {
    let env = process_env();
    let config = wiki::read_config(&env).unwrap_or_else(|e| fail(&e.to_string()));
    let (root, _) = wiki::resolve_wiki_dir(&env).unwrap_or_else(|e| fail(&e.to_string()));
    let cfg = CuratorCfg::from_config(&config, &AppPaths::current(), Some(&root));
    (config, root, cfg)
}

/// `xenolith sign-in claude|codex`: the program's own sign-in, then the curator looks again.
pub fn sign_in(args: &[String]) -> ! {
    let Some(h) = args.first().and_then(|a| Harness::parse(a)).filter(|_| args.len() == 1) else {
        eprintln!("usage: xenolith sign-in claude|codex");
        std::process::exit(2)
    };
    let (_, root, cfg) = setup();
    let agents = &cfg.agents;
    let Some(program) = agents.cfg.program(h) else { fail(&format!("{} is not installed, or not where Xenolith looks (config.json curator.{}Path says where).", h.name(), h.as_str())) };
    println!("Signing {} in ({}). The curator and Ask use this sign-in.\n", h.name(), wiki::disp(&program));
    let r = match h {
        Harness::Claude => xenolith_core::claude::sign_in(&agents.cfg, &program),
        Harness::Codex => xenolith_core::codex::sign_in(&agents.cfg, &program),
    };
    if let Err(e) = r {
        fail(&format!("{} did not start: {e}", wiki::disp(&program)));
    }
    let _ = agents::ask_to_look(&root);
    match agents::state(&agents.look(0), h).trouble {
        None => {
            println!("\n{} is ready.", h.name());
            std::process::exit(0)
        }
        Some(t) => fail(&format!("still {}", t.describe(h))),
    }
}

pub fn run(args: &[String]) -> ! {
    let (config, wiki_dir, cfg) = setup();
    // This runs as the person, so it can look for itself; the window gets it this way too.
    let states = cfg.agents.look(0);
    models::publish(&wiki_dir, &cfg.agents);
    let overview = || models::overview_of(&wiki_dir, &config, &cfg);
    let flag = |name: &str| args.iter().position(|a| a == name).and_then(|i| args.get(i + 1)).map(String::as_str);
    match args.first().map(String::as_str) {
        None | Some("--json") => {
            let o = overview();
            if args.iter().any(|a| a == "--json") {
                println!("{}", serde_json::to_string_pretty(&o).unwrap_or_default());
            } else {
                print!("{}", describe(&o));
            }
            std::process::exit(0);
        }
        Some("check") => {
            if let Err(e) = agents::ask_to_look(&wiki_dir) {
                fail(&e.to_string());
            }
            print!("{}", describe(&overview()));
            let h = Harness::of_model(&cfg.with_choice(&wiki_dir).model);
            std::process::exit(if agents::state(&states, h).ready() { 0 } else { 1 })
        }
        Some(verb @ ("set" | "reset")) => {
            let role = args.get(1).map(String::as_str).unwrap_or_default();
            if !settings::MODEL_ROLES.contains(&role) {
                fail("say which one: curator or ask");
            }
            let (model, effort) = if verb == "reset" {
                (None, None)
            } else {
                let model = args.get(2).filter(|a| !a.starts_with("--")).cloned();
                let effort = flag("--effort").map(String::from);
                if model.is_none() && effort.is_none() {
                    fail("usage: xenolith models set curator|ask <model> [--effort <level>]");
                }
                // What is not given stays as chosen before.
                let keep = settings::model_choice(&wiki_dir, role);
                (model.or(keep.model), effort.or(keep.reasoning_effort))
            };
            let o = overview();
            if !args.iter().any(|a| a == "--force")
                && let Some(why) = models::refusal(model.as_deref(), effort.as_deref(), o[role]["model"].as_str().unwrap_or_default(), Some(&o["available"]).filter(|a| a.is_object()))
            {
                fail(&format!("{why}. Use --force to save it anyway."));
            }
            match settings::set_model(&wiki_dir, role, model.as_deref(), effort.as_deref(), "cli") {
                Ok(_) => {
                    print!("{}", describe(&overview()));
                    std::process::exit(0);
                }
                Err(e) => fail(&e.to_string()),
            }
        }
        _ => fail("usage: xenolith models [--json] | models set curator|ask <model> [--effort <level>] [--force] | models reset curator|ask | models check"),
    }
}

/// The overview as a few lines of text.
fn describe(o: &Value) -> String {
    let s = |v: &Value| v.as_str().unwrap_or_default().to_string();
    let line = |label: &str, role: &str| {
        let r = &o[role];
        let chosen = !r["choice"]["model"].is_null() || !r["choice"]["reasoningEffort"].is_null();
        let follows = role == "ask" && r["choice"]["model"].is_null() && o["defaults"]["ask"]["model"].is_null();
        format!("{label} {}, {} reasoning ({}{})\n", s(&r["model"]), s(&r["reasoningEffort"]), if chosen { "chosen" } else { "default" }, if follows { "; the curator's model" } else { "" })
    };
    let mut out = line("Curator:", "curator") + &line("Ask:    ", "ask");
    out.push('\n');
    for a in o["agents"].as_array().into_iter().flatten() {
        let how = if a["ready"] == true { format!("ready{}  {}", if a["shared"] == true { ", with your own sign-in" } else { "" }, s(&a["path"])) } else { format!("! {}", s(&a["why"])) };
        out.push_str(&format!("{:<12} {how}\n", s(&a["name"])));
    }
    let list = o["available"]["models"].as_array().cloned().unwrap_or_default();
    for a in o["agents"].as_array().into_iter().flatten() {
        let of: Vec<&Value> = list.iter().filter(|m| m["harness"] == a["id"] && m["listed"] == true).collect();
        if of.is_empty() {
            if a["ready"] == true {
                out.push_str(&format!("\nThis {} account's model list is not known yet: it appears after the curator's first run.\n", s(&a["account"])));
            }
            continue;
        }
        out.push_str(&format!("\nThis {} account's models ({}'s list, {}):\n", s(&a["account"]), s(&a["name"]), s(&o["available"]["fetchedAt"][s(&a["id"])])));
        for m in of {
            let efforts: Vec<String> = m["efforts"].as_array().into_iter().flatten().map(s).collect();
            out.push_str(&format!("  {:<18} {:<34} {}\n", s(&m["slug"]), efforts.join(" "), s(&m["description"])));
        }
    }
    for p in o["problems"].as_array().into_iter().flatten() {
        out.push_str(&format!("\n! {}\n", s(p)));
    }
    out.push_str("\nChange: xenolith models set curator|ask <model> [--effort <level>]   (or the window: Status > Models)\n");
    out
}

fn fail(msg: &str) -> ! {
    eprintln!("xenolith models: {msg}");
    std::process::exit(1)
}
