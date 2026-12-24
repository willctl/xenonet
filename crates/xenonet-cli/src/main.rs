//! The xenonet command, in Rust (cli/xenonet.js; docs/design/rust-core.md).
//! Each command lives in commands/. Commands share the core with the
//! service and the MCP servers: they call it directly, or a running
//! XenoNet over its HTTP API. The core's functions they call are in
//! cores/, which drives each slice's Rust natively. `xenonet serve` is the
//! service itself.

mod args;
mod clock;
mod commands;
mod config;
mod cores;
mod js;
mod out;
mod prompt;
mod reach;
mod report;
mod sys;

use args::{parse, Flags, Parsed};
use commands::{alias, find, COMMANDS};
use out::{c, print, Done, Fail};
use serde_json::{json, Value};
use xenonet_api::cores::NetLink;
use xenonet_os::log::{log_dir, ErrInfo, Log, MAX_BYTES};

const VERSION: &str = env!("XENONET_VERSION");

fn help() {
    let shown: Vec<_> = COMMANDS.iter().filter(|c| !c.hidden).collect();
    let usage = |c: &commands::Command| format!("{} {}", c.name, c.args().unwrap_or_default()).trim().to_string();
    let w = shown.iter().map(|c| usage(c).chars().count()).max().unwrap_or(0);
    let list: Vec<String> = shown.iter().map(|cmd| format!("  {:<width$}{}", usage(cmd), c::dim(cmd.about()), width = w + 2)).collect();
    print(format!(
        "{} {}

{}
  xenonet <command> [options]

{}
{}

{}
  --json         JSON, for scripts
  --dev, --demo  XenoNet Dev (port 47842) or its demo (47841), rather than XenoNet
  --port <n>     The XenoNet on this port
  --no-color     Plain text
  -h, --help     Help, for xenonet or a command
  -v, --version  The version

{}
  xenonet doctor
  xenonet agents --repo
  xenonet who src/scene.js
  xenonet connect",
        c::bold("xenonet"),
        c::dim("· the network for SI on this computer"),
        c::bold("Usage"),
        c::bold("Commands"),
        list.join("\n"),
        c::bold("Options"),
        c::bold("Examples"),
    ));
}

fn run(name: &str, args: &[String], flags: &Flags) -> Done {
    if flags.on("help") {
        let Some(cmd) = find(name) else { return Err(Fail::error(format!("no command \"{name}\". xenonet --help lists them."))) };
        print(format!("{}{}\n\n{}", c::bold(format!("xenonet {name}")), cmd.args().map_or(String::new(), |a| format!(" {a}")), commands::help(name)));
        return Ok(0);
    }
    commands::takes::check(name, flags)?;
    commands::run(name, args, flags)
}

/// The tools a connected session calls aren't commands, so a person who
/// types one is told where they are.
const SESSION_TOOLS: [&str; 11] = ["send", "inbox", "peers", "claim", "release", "who_has", "whoami", "focus", "handoff", "delegate", "permission"];

fn unknown_command(name: &str) -> String {
    if SESSION_TOOLS.contains(&name) {
        format!("no command \"{name}\". Sessions use that as a tool, once xenonet connect has added XenoNet to their app. xenonet agents lists them, and xenonet messages shows what they said.")
    } else {
        format!("no command \"{name}\". xenonet --help lists them.")
    }
}

fn main_of(argv: &[String]) -> Done {
    let Parsed { mut flags, rest } = parse(argv);
    out::set_color(!(flags.is_false("color") || flags.on("json")));
    let mut words = rest.into_iter();
    let name = words.next().filter(|n| !n.is_empty()).map(|n| alias(&n).to_string());
    let args: Vec<String> = words.collect();
    if flags.on("version") {
        let version = sys::version(VERSION);
        print(if flags.on("json") { xenonet_text::json::stringify(&json!({ "version": version }), 0) } else { format!("xenonet {version}") });
        return Ok(0);
    }
    // What this binary is as installed XenoNet's launcher, a copy of the
    // Tools' (docs/design/contracts.md, "Integration points"): launcher 3, with no
    // node of its own.
    if flags.on("launcher") && name.is_none() {
        print(xenonet_text::json::stringify(&json!({ "launcher": 3, "protocol": 1, "tools": VERSION, "node": null }), 0));
        return Ok(0);
    }
    let Some(name) = name else {
        if flags.on("help") {
            help();
            return Ok(0);
        }
        return run("status", &[], &flags);
    };
    if name == "help" {
        let Some(first) = args.first().filter(|a| !a.is_empty()) else {
            help();
            return Ok(0);
        };
        flags.set("help", Value::Bool(true));
        return run(alias(first), &[], &flags);
    }
    if find(&name).is_none() {
        return Err(Fail::new(unknown_command(&name), 2));
    }
    run(&name, &args, &flags)
}

// What XenoNet didn't expect (not a Fail, which says how it was used
// wrong) goes in its error log too, which xenonet logs reads.
fn log_error(fail: &Fail, argv: &[String]) {
    let dir = log_dir(&sys::state_dir(false));
    let first = argv.iter().find(|a| !a.starts_with('-'));
    let code = match first {
        Some(n) if !n.is_empty() && n.bytes().all(|b| b.is_ascii_lowercase()) => format!("cli.{n}"),
        _ => "cli.command".into(),
    };
    let err = ErrInfo { message: Some(fail.message.clone()), stack: None, code: None };
    Log::new(Some(&dir), "cli", None, None, &sys::home(), MAX_BYTES).write("error", &code, Some(&fail.message), Some(&err), None, None, out::now());
}

/// `xenonet serve`: the service, with each core its crate's
/// implementation: the demo's world first, which moves the
/// folders the rest use, then the one store, what it saves for you, the
/// map, the engine and actors, then the app's parts and the console's,
/// each given the settings it reads.
fn serve(args: &[String]) -> i32 {
    serve_as(args, None)
}

/// `serve`, as the throwaway program when `prepare` is given: the gate that
/// sets the mode up and may refuse the start.
fn serve_as(args: &[String], prepare: Option<xenonet_service::serve::Prepare>) -> i32 {
    xenonet_service::serve::run_prepared(
        args,
        VERSION,
        Box::new(|config, env| {
            let mut cores = xenonet_api::cores::Cores::pending(config.actors, config.assistant);
            let home = config.home.clone();
            let demo = xenonet_state::runtime::demo_world(&mut cores, config.demo, config.port);
            config.take_world(&*cores.demo);
            let map = xenonet_state::runtime::Settings {
                demo: config.demo,
                dev: config.dev,
                home,
                cache_dir: config.cache_dir.clone(),
                root: config.root.clone(),
                world: config.world.clone(),
            };
            // The one store, which every part that keeps something keeps in;
            // what XenoNet saves for you is its first core.
            let db = xenonet_service::compose::runtime::open_store(&config.state_dir, env);
            if let Some(db) = &db {
                // The demo's made-up world makes the same ids each run.
                if config.demo {
                    xenonet_service::compose::runtime::seed_ids(db, "demo");
                }
                cores.store = std::sync::Arc::new(xenonet_saved::Saved::new(db.clone()));
            }
            xenonet_state::runtime::wire(&mut cores, &map, demo, env);
            let setup = xenonet_service::compose::runtime::Setup {
                demo: config.demo,
                actors: config.actors,
                port: config.port,
                home: config.home.clone(),
                state_dir: config.state_dir.clone(),
                projects_dir: config.projects_dir.clone(),
                version: env.version.clone(),
                root: config.root.clone(),
                runs_bin: config.runs_bin.clone(),
                permission_hold_ms: config.permission_hold_ms,
                launcher_exec: config.launcher_exec.clone(),
                made_up: xenonet_service::compose::runtime::actors::MadeUp { sessions: xenonet_demo::session_titles(), claude_account: xenonet_demo::demo_claude_account },
                db,
            };
            // The engine's world, which the network's link plugs into once
            // the service has made it.
            let connect = xenonet_service::compose::connect::ConnectDriver::new(&setup);
            if let Some(world) = xenonet_service::compose::runtime::wire(&mut cores, setup, env) {
                // The apps that start over ACP, on the generic ACP client.
                xenonet_service::compose::acp::plug(&world);
                cores.connect = std::sync::Arc::new(connect);
                cores.on_net = Some(std::sync::Arc::new(move |svc: &dyn NetLink| {
                    xenonet_service::compose::runtime::network::plug(&world, svc);
                }));
            }
            let app = xenonet_service::compose::app::Settings {
                demo: config.demo,
                dev: config.dev,
                port: config.port,
                name: config.name.clone(),
                instance: config.instance.clone(),
                launcher_exec: config.launcher_exec.clone(),
                home: config.home.clone(),
                projects_dir: config.projects_dir.clone(),
                state_dir: config.state_dir.clone(),
                cache_dir: config.cache_dir.clone(),
                root: config.root.clone(),
                world: config.world.clone(),
            };
            xenonet_service::compose::app::wire(&mut cores, &app, env);
            xenonet_console::wire(&mut cores, config.demo, config.port, &config.state_dir, env, xenonet_service::compose::app::vault(config.demo));
            // The terminal drawer's shells live in the service.
            cores.terminals = std::sync::Arc::new(xenonet_service::terminals::Shells::new());
            cores
        }),
        prepare,
    )
}

/// The throwaway program (docs/design/test-identity.md): the same service
/// with the mode on, behind the `throwaway` feature, started by its own
/// file name and by no flag or variable that `xenonet` reads.
#[cfg(feature = "throwaway")]
fn throwaway(args: &[String]) -> i32 {
    let exe = std::env::current_exe().ok().and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned())).unwrap_or_default();
    eprintln!("[xenonet] {}", xenonet_service::throwaway::MARKER);
    // iroh's own logs for the lab, to the program's stderr (its log file),
    // only when RUST_LOG is set. No shipped program has this.
    #[cfg(feature = "lab-log")]
    if std::env::var_os("RUST_LOG").is_some() {
        let _ = tracing_subscriber::fmt().with_env_filter(tracing_subscriber::EnvFilter::from_default_env()).with_ansi(false).with_writer(std::io::stderr).try_init();
    }
    serve_as(args, Some(Box::new(move |config| xenonet_service::throwaway::prepare(config, &exe))))
}

fn main() {
    xenonet_platforms::install();
    let argv: Vec<String> = std::env::args().skip(1).collect();
    #[cfg(feature = "throwaway")]
    if std::env::current_exe().ok().and_then(|p| p.file_name().map(|n| n == "xenonet-throwaway")).unwrap_or(false) {
        // This program only serves; there is no other command in it.
        std::process::exit(throwaway(argv.strip_prefix(&["serve".to_string()]).unwrap_or(&argv)));
    }
    if argv.first().map(String::as_str) == Some("serve") {
        std::process::exit(serve(&argv[1..]));
    }
    let code = match main_of(&argv) {
        Ok(code) => code,
        // A message; there's no stack to show with XENONET_DEBUG=1 here.
        Err(fail) => {
            out::eprint(format!("xenonet: {}", fail.message));
            if !fail.expected {
                log_error(&fail, &argv);
            }
            fail.code
        }
    };
    std::process::exit(if code == 0 && out::wrote_badly() { 1 } else { code });
}

#[cfg(test)]
mod tests {
    use super::unknown_command;

    #[test]
    fn a_session_tool_typed_as_a_command_says_where_it_lives() {
        assert!(unknown_command("send").contains("xenonet connect"));
        assert_eq!(unknown_command("frobnicate"), "no command \"frobnicate\". xenonet --help lists them.");
    }
}
