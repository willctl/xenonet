//! `xenolith root`: where the memory this machine's apps use is kept and curated. One machine is
//! the root: it curates its own memory (machine:local) and shares it. Another follows it: it keeps
//! a synced copy to read, its apps' notes go to the root, and it curates nothing of it.
//!
//!   xenolith root [--json]             whose memory this machine's apps use
//!   xenolith root follow [<space>]     use the memory another machine shares with this one
//!   xenolith root here                 use this machine's own again
//!
//! Sharing is the root's side, through XenoNet's window (Network settings > Shared context) or an
//! invite (`xenolith invite`). What this command changes is the default space (config.json
//! `defaultSpace`, as `xenolith spaces default` does), so nothing here gives anyone access.

use crate::access_cli::root;
use serde_json::{Value, json};
use xenolith_core::paths::AppPaths;
use xenolith_core::spaces::{self, SpaceId};
use xenolith_core::{audit, chains, wiki};

fn fail(msg: &str) -> ! {
    eprintln!("xenolith root: {msg}");
    std::process::exit(1)
}

pub fn run(args: &[String]) -> ! {
    let json_out = args.iter().any(|a| a == "--json");
    let words: Vec<&str> = args.iter().map(String::as_str).filter(|a| *a != "--json").collect();
    let (paths, root) = (AppPaths::current(), root());
    let elsewhere = chains::curated_elsewhere(&paths);
    let followed: Vec<SpaceId> = spaces::list(&root).into_iter().filter(|s| elsewhere.contains(&s.to_string())).collect();
    let machines: Vec<&SpaceId> = followed.iter().filter(|s| s.is_machine_local()).collect();
    let set = |id: Option<&SpaceId>| {
        spaces::set_default(&crate::mcp::env(), &root, id).unwrap_or_else(|e| fail(&e.to_string()));
        audit::best_effort(&paths, "space", "you", vec![("event", json!("default")), ("space", id.map_or(Value::Null, |i| json!(i.to_string())))]);
    };
    match words.as_slice() {
        [] => {}
        ["follow", rest @ ..] if rest.len() <= 1 => {
            let id = match rest.first() {
                Some(s) => {
                    let id = SpaceId::parse(s).unwrap_or_else(|e| fail(&e.to_string()));
                    if !followed.contains(&id) {
                        fail(&format!("{id} is not a space another machine shares with this one (`{} spaces` lists what is here)", xenolith_core::agents::xenolith()));
                    }
                    id
                }
                None => match machines.as_slice() {
                    [one] => (*one).clone(),
                    [] => fail(
                        "no other machine shares its memory with this one yet. On the machine that should be the root, share machine:local: in XenoNet's window (Network settings > Shared context), or with `xenolith invite machine:local`",
                    ),
                    many => fail(&format!("more than one machine shares its memory with this one; name one: {}", many.iter().map(|s| s.to_string()).collect::<Vec<_>>().join(", "))),
                },
            };
            set(Some(&id));
        }
        ["here"] => set(None),
        _ => {
            eprintln!("usage: xenolith root [--json] | xenolith root follow [<space>] | xenolith root here");
            std::process::exit(2)
        }
    }
    let default = spaces::default_here(&root);
    let id = default.space().cloned().unwrap_or_else(SpaceId::local);
    let away = elsewhere.contains(&id.to_string());
    let chain = chains::of_address(&paths, &id).map(|(_, s)| chains::describe(&s)).unwrap_or(Value::Null);
    let pages = wiki::list_pages(&spaces::space_dir(&root, &id)).map_or(0, |p| p.len());
    let shared: Vec<String> = chains::of_address(&paths, &id)
        .filter(|_| !away)
        .map(|(_, s)| {
            let networks = chains::network_shares(&s).into_iter().map(|(n, l)| format!("{n} ({})", l.as_str()));
            networks.chain(chains::members(&s).into_iter().map(|m| format!("{} ({})", m.key, m.level.as_str()))).collect()
        })
        .unwrap_or_default();
    let offered: Vec<String> = machines.iter().filter(|m| **m != &id).map(|m| m.to_string()).collect();
    if json_out {
        println!("{}", json!({ "space": id.to_string(), "root": !away, "curator": chain["curator"], "pages": pages, "sharedWith": shared, "offered": offered, "problem": default.problem() }));
        std::process::exit(0)
    }
    if away {
        println!("This machine's apps use {id} ({pages} pages), which another machine curates ({}).", chain["curator"].as_str().unwrap_or("?"));
        println!("It keeps a synced copy to read, sends that machine its notes, and needs no Claude or Codex sign-in for it.");
        println!("Its own memory stays in machine:local. `{} root here` goes back to it.", xenolith_core::agents::xenolith());
    } else {
        println!("This machine is the root: its apps use {id} ({pages} pages), which it curates itself.");
        println!("{}", if shared.is_empty() { "No other machine shares it.".into() } else { format!("Shared with: {}", shared.join(", ")) });
        if !offered.is_empty() {
            println!("Another machine shares its memory with this one ({}). `{} root follow` uses it instead.", offered.join(", "), xenolith_core::agents::xenolith());
        }
    }
    if let Some(p) = default.problem() {
        println!("! {p}");
    }
    std::process::exit(0)
}
