//! Spaces and who may use them, from a terminal (xenolith_core::spaces and access):
//!
//!   xenolith spaces [--json]                          the spaces, each one's pages and its chain
//!                                                      (id, what it's about, owner, curator)
//!   xenolith spaces default [<space> | --clear] [--json]
//!                                                      this machine's default space, the one a call
//!                                                      that names no space works in (config.json's
//!                                                      defaultSpace): show it, set it to a space held
//!                                                      here, or clear it
//!   xenolith spaces add <space> [--identity <name>]   start a space; a project's identities let
//!                                                      identity:<name> grants reach it
//!   xenolith spaces bind <space> [--project prj_…] [--repo <remote>] [--run] [--json]
//!   xenolith spaces draft <space> (--move-owner prs_… | --share-network net_… [--level <l>])
//!                     [--person-head <h>]        the next entry of a space this Xenolith curates,
//!                                                for the person's device to sign (JSON)
//!   xenolith spaces sequence <space>             appends the signed entry read from stdin
//!                                                      tie a space made under its name to its
//!                                                      project: what it would do, and with --run,
//!                                                      do it through the service (the owner key)
//!   xenolith grant <subject> <scope> [--days N]       allow a subject (actor:<slug>, client:<id>)
//!                                                      a scope, for N days (30)
//!   xenolith revoke <subject> [<scope>]               take its grants away: all, or one scope
//!   xenolith access [--json]                          the policy: grants, tokens (never secrets), spaces
//!   xenolith access local <read|append|write|admin|none>
//!                                                      what this machine's own processes may do
//!                                                      without a token (admin by default)
//!   xenolith token create <subject> [--scope "<scopes>"] [--label <text>] [--days N]
//!                                                      a token for the subject, shown once, minted
//!                                                      by the running service (the owner key); its
//!                                                      scopes default to what the subject is
//!                                                      granted now
//!   xenolith token revoke <tok_…|subject>             revoke one token, or every token of a subject
//!   xenolith audit [verify | tail [N]] [--json]       check the audit chain, or show its last entries
//!
//! Each change goes in the audit chain (xenolith_core::audit) as made by "you".

use serde_json::{Value, json};
use std::path::PathBuf;
use xenolith_core::access::{self, GRANT_MS, Policy, format_scope, format_selector, parse_scope};
use xenolith_core::audit;
use xenolith_core::chains;
use xenolith_core::paths::AppPaths;
use xenolith_core::spaces::{self, SpaceId};
use xenolith_core::text::{from_ms, local_iso, now_ms};
use xenolith_core::wiki;

fn fail(msg: &str) -> ! {
    eprintln!("xenolith: {msg}");
    std::process::exit(1)
}

/// The default space as JSON: what is set, and what is wrong with it.
pub fn default_json(d: &spaces::DefaultSpace) -> Value {
    match d {
        spaces::DefaultSpace::Unset => json!({ "set": false }),
        spaces::DefaultSpace::Held(id) => json!({ "set": true, "space": id.to_string() }),
        spaces::DefaultSpace::Unusable { text, why } => json!({ "set": true, "space": text, "problem": why }),
    }
}

fn usage() -> ! {
    eprintln!(
        "usage: xenolith spaces [add <space> [--identity <name>]] [--json] | xenolith spaces default [<space> | --clear] | xenolith spaces bind <space> [--project prj_…] [--repo <remote>] [--run] | xenolith grant <subject> <scope> [--days N] | xenolith revoke <subject> [<scope>] | xenolith access [--json] | xenolith access local <read|append|write|admin|none> | xenolith token create <subject> [--scope \"<scopes>\"] [--label <text>] [--days N] | xenolith token revoke <tok_…|subject> | xenolith audit [verify | tail [N]] [--json]"
    );
    std::process::exit(2)
}

pub fn root() -> PathBuf {
    match wiki::resolve_wiki_dir(&crate::mcp::env()) {
        Ok((d, _)) => d,
        Err(e) => fail(&e.to_string()),
    }
}

/// The folder, set up before a space is made in it, as every program that may make it first does
/// (xenolith_core::upgrade::open_folder).
fn opened_root(paths: &AppPaths) -> PathBuf {
    let root = root();
    xenolith_core::upgrade::open_folder(paths, &root).unwrap_or_else(|e| fail(&e.to_string()));
    root
}

fn positional(args: &[String]) -> Vec<&str> {
    let mut out = vec![];
    let mut skip = false;
    for a in args {
        if skip {
            skip = false;
        } else if matches!(a.as_str(), "--days" | "--identity" | "--label" | "--scope" | "--hours" | "--project" | "--repo" | "--move-owner" | "--share-network" | "--level" | "--person-head") {
            skip = true;
        } else if !a.starts_with("--") {
            out.push(a.as_str());
        }
    }
    out
}

fn opts<'a>(args: &'a [String], name: &str) -> Vec<&'a str> {
    args.windows(2).filter(|w| w[0] == name).map(|w| w[1].as_str()).collect()
}

fn when(ms: i64) -> String {
    local_iso(&from_ms(ms))
}

/// The one space a selector names exactly (project:atlas, by:hermes → actor:hermes), if any:
/// a grant on it starts it, so a subject that may only append there can.
fn named_space(scope: &access::Scope) -> Option<SpaceId> {
    let [(k, v)] = scope.selector.terms.as_slice() else { return None };
    if v.ends_with('*') {
        return None;
    }
    let kind = if k == "by" { "actor" } else { k.as_str() };
    SpaceId::parse(&format!("{kind}:{v}")).ok()
}

pub fn run(cmd: &str, args: &[String]) -> ! {
    let json_out = args.iter().any(|a| a == "--json");
    let paths = AppPaths::current();
    let now = now_ms();
    let pos = positional(args);
    match (cmd, pos.as_slice()) {
        ("spaces", []) => {
            let root = root();
            let policy = access::load(&paths);
            let default = spaces::default_here(&root);
            let list: Vec<Value> = spaces::list(&root)
                .into_iter()
                .map(|id| {
                    let dir = spaces::space_dir(&root, &id);
                    let pages = wiki::list_pages(&dir).map(|p| p.len()).unwrap_or(0);
                    // Its chain, as the state folder has it: none until the upgrade from 1.x has
                    // run and the service founds it, and none for a copy of a space another
                    // machine curates.
                    let chain = chains::of_address(&paths, &id).map(|(_, s)| chains::describe(&s)).unwrap_or(Value::Null);
                    json!({ "space": id.to_string(), "pages": pages, "identities": policy.facts(&id).identities, "chain": chain, "default": default.space() == Some(&id) })
                })
                .collect();
            if json_out {
                println!("{}", json!({ "spaces": list, "defaultSpace": default_json(&default) }));
            } else {
                for s in &list {
                    let ids =
                        s["identities"].as_array().filter(|a| !a.is_empty()).map(|a| format!("  (identity {})", a.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(", "))).unwrap_or_default();
                    let chain = match s["chain"]["id"].as_str() {
                        Some(id) => format!("  {id}, about {}{}", s["chain"]["about"].as_str().unwrap_or("?"), if s["chain"]["weaker"] == true { ", owned by this Xenolith's owner key" } else { "" }),
                        None if !xenolith_core::upgrade::stage(&paths).is_ok_and(|s| s.upgraded()) => "  (no chain yet: the upgrade from 1.x is waiting, see `xenolith upgrade`)".into(),
                        None => "  (no chain yet)".into(),
                    };
                    let mark = if s["default"] == true { "  (this machine's default)" } else { "" };
                    println!("{:<32} {:>4} page(s){ids}{chain}{mark}", s["space"].as_str().unwrap_or(""), s["pages"]);
                }
                if let Some(problem) = default.problem() {
                    println!("! {problem}");
                }
            }
            std::process::exit(0)
        }
        ("spaces", ["default", rest @ ..]) if rest.len() <= 1 => {
            let root = root();
            let env = crate::mcp::env();
            let clear = args.iter().any(|a| a == "--clear");
            if clear && !rest.is_empty() {
                usage()
            }
            if clear || !rest.is_empty() {
                let id = rest.first().map(|s| SpaceId::parse(s).unwrap_or_else(|e| fail(&e.to_string())));
                let file = spaces::set_default(&env, &root, id.as_ref()).unwrap_or_else(|e| fail(&e.to_string()));
                audit::best_effort(&paths, "space", "you", vec![("event", json!("default")), ("space", id.as_ref().map(|i| json!(i.to_string())).unwrap_or(Value::Null))]);
                if !json_out {
                    match &id {
                        Some(id) => println!("{id} is now this machine's default space ({}). A running service uses it at once.", wiki::disp(&file)),
                        None => println!("Cleared: calls that name no space go to machine:local again."),
                    }
                }
            }
            let default = spaces::default_here(&root);
            if json_out {
                println!("{}", default_json(&default));
            } else if clear || !rest.is_empty() {
            } else if let Some(id) = default.space() {
                println!("{id}");
            } else if let Some(problem) = default.problem() {
                println!("{problem}");
            } else {
                println!("No default space is set: calls that name no space go to machine:local. `xenolith spaces default <space>` sets one.");
            }
            std::process::exit(0)
        }
        ("spaces", ["bind", space]) => {
            let id = SpaceId::parse(space).unwrap_or_else(|e| fail(&e.to_string()));
            let to =
                opts(args, "--project").first().map(|p| chains::EntityRef::parse(p).ok().filter(|e| e.kind() == "project").unwrap_or_else(|| fail(&format!("\"{p}\" is not a project's id (prj_…)"))));
            let repo = opts(args, "--repo").first().copied();
            let plan = chains::bind_plan(&paths, &id, to.as_ref(), repo).unwrap_or_else(|e| fail(&e));
            if !args.iter().any(|a| a == "--run") {
                if json_out {
                    println!("{}", json!({ "dryRun": true, "plan": plan }));
                } else {
                    println!("{} ({}) is about {}.", plan["space"].as_str().unwrap_or(""), plan["id"].as_str().unwrap_or(""), plan["about"].as_str().unwrap_or(""));
                    if let Some(r) = plan["repo"].as_str() {
                        println!("Its repo: {r}.");
                    }
                    match plan["why"].as_str() {
                        None => println!("--run would tie it to {}.", plan["to"].as_str().unwrap_or("")),
                        Some(why) => println!("It can't be bound now: {why}."),
                    }
                    println!("Nothing was changed: this was a dry run.");
                }
                std::process::exit(0)
            }
            let Some(to) = to else { fail(plan["why"].as_str().unwrap_or("name the project with --project prj_…")) };
            match crate::owner_client::post("/api/spaces/bind", &json!({ "space": id.to_string(), "to": to.to_string() })) {
                Ok((200, v)) => {
                    if json_out {
                        println!("{}", json!({ "bound": true, "chain": v }));
                    } else {
                        println!("{id} is now about {}.", v["about"].as_str().unwrap_or(""));
                    }
                    std::process::exit(0)
                }
                Ok((_, v)) => fail(&format!("not bound: {}", v["error"].as_str().unwrap_or("the service refused"))),
                Err(e) => fail(&e),
            }
        }
        ("spaces", ["draft", space]) => {
            let id = SpaceId::parse(space).unwrap_or_else(|e| fail(&e.to_string()));
            let mut body = json!({ "space": id.to_string() });
            if let Some(to) = opts(args, "--move-owner").first() {
                body["moveOwner"] = json!(to);
            }
            if let Some(n) = opts(args, "--share-network").first() {
                body["shareNetwork"] = json!(n);
                body["level"] = json!(opts(args, "--level").first().copied().unwrap_or("read"));
            }
            if let Some(h) = opts(args, "--person-head").first() {
                body["personHead"] = json!(h);
            }
            match crate::owner_client::post("/api/spaces/draft", &body) {
                Ok((200, v)) => {
                    println!("{v}");
                    std::process::exit(0)
                }
                Ok((_, v)) => fail(&format!("no draft: {}", v["error"].as_str().unwrap_or("the service refused"))),
                Err(e) => fail(&e),
            }
        }
        ("spaces", ["sequence", space]) => {
            use std::io::Read as _;
            let id = SpaceId::parse(space).unwrap_or_else(|e| fail(&e.to_string()));
            let mut text = String::new();
            let _ = std::io::stdin().read_to_string(&mut text);
            let entry: Value = serde_json::from_str(text.trim()).unwrap_or_else(|_| fail("give the signed entry as JSON on stdin"));
            let entry = if entry["entry"].is_object() { entry["entry"].clone() } else { entry };
            match crate::owner_client::post("/api/spaces/sequence", &json!({ "space": id.to_string(), "entry": entry })) {
                Ok((200, v)) => {
                    println!("{v}");
                    std::process::exit(0)
                }
                Ok((_, v)) => fail(&format!("not appended: {}", v["error"].as_str().unwrap_or("the service refused"))),
                Err(e) => fail(&e),
            }
        }
        ("spaces", ["add", space]) => {
            let id = SpaceId::parse(space).unwrap_or_else(|e| fail(&e.to_string()));
            let identities: Vec<String> = opts(args, "--identity").iter().map(|i| i.trim().to_lowercase()).filter(|i| !i.is_empty()).collect();
            if !identities.is_empty() && id.kind != "project" {
                fail("--identity is for project spaces: an identity's own space is identity:<name>");
            }
            let root = opened_root(&paths);
            let dir = spaces::create(&root, &id).unwrap_or_else(|e| fail(&e.to_string()));
            if !identities.is_empty() {
                access::update(&paths, |p| {
                    p.spaces.entry(id.to_string()).or_default().identities = identities.clone();
                    Ok(())
                })
                .unwrap_or_else(|e| fail(&e.to_string()));
            }
            audit::best_effort(
                &paths,
                "space",
                "you",
                vec![("space", json!(id.to_string())), ("event", json!("added")), ("identities", if identities.is_empty() { Value::Null } else { json!(identities) })],
            );
            if json_out {
                println!("{}", json!({ "space": id.to_string(), "identities": identities }));
            } else {
                println!("Space {id} is ready at {}.", wiki::disp(&dir));
            }
            std::process::exit(0)
        }
        ("grant", [subject, scope]) => {
            let scope = parse_scope(scope).unwrap_or_else(|| fail(&format!("\"{scope}\" is not a scope: use ctx:<read|append|write|admin>[:<selector>], e.g. ctx:read:project:atlas")));
            let days = opts(args, "--days").first().map(|d| d.parse::<f64>().unwrap_or_else(|_| fail("--days takes a number")));
            let ms = days.map_or(GRANT_MS, |d| ((d * 86_400_000.0) as i64).clamp(60_000, 3650 * 86_400_000));
            let g = access::update(&paths, |p| p.grant(subject, scope.clone(), ms, "you", now)).unwrap_or_else(|e| fail(&e.to_string()));
            audit::best_effort(&paths, "grant", "you", vec![("subject", json!(g.subject)), ("scope", json!(format_scope(&g.scope))), ("expiresAt", json!(g.expires_at))]);
            if let Some(id) = named_space(&scope).filter(|id| !id.is_local()) {
                spaces::create(&opened_root(&paths), &id).unwrap_or_else(|e| fail(&e.to_string()));
            }
            if json_out {
                println!("{}", json!({ "subject": g.subject, "scope": format_scope(&g.scope), "expiresAt": g.expires_at }));
            } else {
                println!("{} may now {} in {} until {}.", g.subject, g.scope.level.as_str(), format_selector(&g.scope.selector), when(g.expires_at));
            }
            std::process::exit(0)
        }
        ("revoke", [subject, rest @ ..]) if rest.len() <= 1 => {
            let scope = rest.first().map(|s| parse_scope(s).unwrap_or_else(|| fail(&format!("\"{s}\" is not a scope"))));
            let n = access::update(&paths, |p| Ok(p.revoke(subject, scope.as_ref()))).unwrap_or_else(|e| fail(&e.to_string()));
            audit::best_effort(&paths, "revoke", "you", vec![("subject", json!(subject)), ("scope", scope.as_ref().map(|s| json!(format_scope(s))).unwrap_or(Value::Null)), ("revoked", json!(n))]);
            if json_out {
                println!("{}", json!({ "revoked": n }));
            } else {
                println!("Revoked {n} grant(s) of {subject}.");
            }
            std::process::exit(0)
        }
        ("token", ["create", subject]) => {
            let scopes = match opts(args, "--scope").first() {
                Some(text) => access::parse_scope_list(text).unwrap_or_else(|e| fail(&e.to_string())),
                // What the subject is granted now: the token asks for no more, and no less.
                None => {
                    let p = access::load(&paths);
                    let granted: Vec<access::Scope> = p.grants.iter().filter(|g| g.subject == *subject && g.expires_at > now).map(|g| g.scope.clone()).collect();
                    if granted.is_empty() {
                        fail(&format!("{subject} has no grants, so a token would reach nothing. Grant it a scope first (xenolith grant), or pass --scope."));
                    }
                    granted
                }
            };
            let days = opts(args, "--days").first().map(|d| d.parse::<f64>().unwrap_or_else(|_| fail("--days takes a number")));
            let until = days.map(|d| now + ((d * 86_400_000.0) as i64).clamp(60_000, 3650 * 86_400_000));
            let label = opts(args, "--label").first().copied().unwrap_or("");
            // Only the running service mints: its token root lives in its memory alone.
            let body = json!({ "subject": subject, "scopes": scopes.iter().map(format_scope).collect::<Vec<_>>(), "label": label, "until": until });
            let made = match crate::owner_client::post("/api/tokens", &body) {
                Ok((200, v)) => v,
                Ok((_, v)) => fail(&format!("no token: {}", v["error"].as_str().unwrap_or("the service refused"))),
                Err(e) => fail(&e),
            };
            if json_out {
                println!("{made}");
            } else {
                println!("{}", made["token"].as_str().unwrap_or(""));
                eprintln!(
                    "Token {} for {} ({}), until {}. It is shown once: give it to the agent as Authorization: Bearer, or as XENOLITH_TOKEN for a stdio server.",
                    made["id"].as_str().unwrap_or(""),
                    made["subject"].as_str().unwrap_or(""),
                    made["scopes"].as_array().into_iter().flatten().filter_map(Value::as_str).collect::<Vec<_>>().join(" "),
                    when(made["expiresAt"].as_i64().unwrap_or(0))
                );
            }
            std::process::exit(0)
        }
        ("token", ["revoke", which]) => {
            let gone = access::update(&paths, |p| Ok(p.revoke_token(which))).unwrap_or_else(|e| fail(&e.to_string()));
            // Their revocation ids, never a token.
            audit::best_effort(&paths, "token-revoked", "you", vec![("which", json!(which)), ("revocations", json!(gone))]);
            let n = gone.len();
            if json_out {
                println!("{}", json!({ "revoked": n }));
            } else {
                println!("Revoked {n} token(s).");
            }
            std::process::exit(if n == 0 { 1 } else { 0 })
        }
        ("audit", rest) if rest.is_empty() || rest == ["verify"] => {
            let file = audit::chain_file(&paths);
            let v = audit::verify(&file).unwrap_or_else(|e| fail(&e.to_string()));
            if json_out {
                println!("{}", json!({ "lines": v.lines, "head": v.head, "broken": v.broken.as_ref().map(|(n, why)| json!({ "line": n, "why": why })) }));
            } else if let Some((line, why)) = &v.broken {
                println!("The audit chain breaks at line {line} of {}: {why}.", wiki::disp(&file));
            } else {
                println!("The audit chain holds: {} entries, last hash {}.", v.lines, v.head);
            }
            std::process::exit(if v.broken.is_some() { 1 } else { 0 })
        }
        ("audit", ["tail", rest @ ..]) if rest.len() <= 1 => {
            let n = rest.first().map(|n| n.parse::<usize>().unwrap_or_else(|_| fail("tail takes a number"))).unwrap_or(20);
            let lines = audit::tail(&audit::chain_file(&paths), n);
            if json_out {
                println!("{}", json!({ "entries": lines }));
            } else {
                for l in &lines {
                    let skip = ["seq", "at", "kind", "who", "prev", "hash"];
                    let rest: Vec<String> = l
                        .as_object()
                        .into_iter()
                        .flatten()
                        .filter(|(k, _)| !skip.contains(&k.as_str()))
                        .map(|(k, v)| format!("{k}={}", v.as_str().map(String::from).unwrap_or_else(|| v.to_string())))
                        .collect();
                    println!(
                        "{:>5} {} {:<13} {:<28} {}",
                        l["seq"].as_i64().unwrap_or(0),
                        l["at"].as_str().unwrap_or(""),
                        l["kind"].as_str().unwrap_or(""),
                        l["who"].as_str().unwrap_or(""),
                        rest.join(" ")
                    );
                }
            }
            std::process::exit(0)
        }
        ("access", ["local", level]) => {
            // What a process on this machine may do without a token. "none" when anyone reaches
            // the port through a tunnel that looks local: give each client its own token instead.
            let want = match level.to_ascii_lowercase().as_str() {
                "none" => None,
                l => Some(access::Level::parse(l).unwrap_or_else(|| fail(&format!("\"{level}\" is not a level: use read, append, write, admin or none")))),
            };
            access::update(&paths, |p| {
                p.local = want;
                Ok(())
            })
            .unwrap_or_else(|e| fail(&e.to_string()));
            let shown = want.map_or("none", access::Level::as_str);
            audit::best_effort(&paths, "local", "you", vec![("level", json!(shown))]);
            if json_out {
                println!("{}", json!({ "local": shown }));
            } else if want.is_none() {
                println!("This machine's processes now need a token too.");
            } else {
                println!("This machine's processes may now {shown} without a token.");
            }
            std::process::exit(0)
        }
        ("access", []) => {
            let p = access::load(&paths);
            if json_out {
                let mut v = p.to_json();
                for t in v["tokens"].as_array_mut().into_iter().flatten() {
                    t["id"] = json!(access::handle_of(t["revocation"].as_str().unwrap_or("")));
                }
                if let Some(problem) = &p.problem {
                    v["problem"] = json!(problem);
                }
                println!("{v}");
                std::process::exit(0)
            }
            print_policy(&p, now);
            std::process::exit(0)
        }
        _ => usage(),
    }
}

fn print_policy(p: &Policy, now: i64) {
    if let Some(problem) = &p.problem {
        println!("! {problem}");
    }
    println!("Processes on this machine, without a token: {}.", p.local.map_or("nothing (\"local\": \"none\")", |l| l.as_str()));
    if p.grants.is_empty() {
        println!("No grants: no token can reach any space.");
    }
    for g in &p.grants {
        let state = if g.expires_at <= now { "expired" } else { "until" };
        println!("grant  {:<24} {:<40} {state} {}", g.subject, format_scope(&g.scope), when(g.expires_at));
    }
    for t in &p.tokens {
        let scopes: Vec<String> = t.scopes.iter().map(format_scope).collect();
        let exp = format!("{} {}", if t.expires_at <= now { "expired" } else { "until" }, when(t.expires_at));
        println!("token  {} {:<24} {} {exp}{}", t.id, t.subject, scopes.join(" "), if t.label.is_empty() { String::new() } else { format!(" ({})", t.label) });
    }
}
