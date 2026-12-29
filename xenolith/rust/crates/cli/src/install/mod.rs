//! `xenolith install` / `uninstall`: sets Xenolith up for every app on this computer, and takes
//! it out again. Idempotent: re-running upgrades in place and never touches wiki content. Every
//! existing config file is backed up once as <file>.bak-xenolith and merged, never replaced.
//!
//!   xenolith install [--wiki-dir <path>] [--port N] [--no-approve | --approve] [--from <dir>] [--sandbox <dir>]
//!   xenolith uninstall [--sandbox <dir>]
//!   xenolith install-service [--user-sid S-1-...] [--log <file>]   (Windows, elevated; install runs it)
//!   xenolith uninstall-service                                    (Windows, elevated)
//!
//! --from: the folder with xenolith, xenolith-service, xenolith-tray, ui/ and icons/ (default: next to this program;
//! in the repository, rust/target/release with dist/ built). --sandbox: a fake home for tests: files
//! and configs only, no service, no sign-in entries, no app CLIs.

pub(crate) mod apps;
pub(crate) mod files;
#[cfg(any(target_os = "linux", windows))]
mod launcher;
pub(crate) mod places;
#[cfg(unix)]
pub(crate) mod posix;
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
mod posix_app;
pub(crate) mod sys;
#[cfg(windows)]
pub(crate) mod windows;

use files::{
    CLAUDE_ALLOW, POINTER, SERVER, backup_once, claude_allow_remove, claude_allow_set, codex_hooks_remove, codex_hooks_set, edit_file, read_json, read_text, remove_block, render_plugin, to_json,
    toml_remove_approval, toml_set_approval, tree_hash, upsert_block, write_lf,
};
use places::{EXE, Places, fwd};
use serde_json::{Map, Value, json};
use std::path::{Path, PathBuf};
use std::time::Duration;
use sys::{claude_desktop_running, run, run_in, which};
use xenolith_core::agents;

#[derive(Debug)]
pub struct InstallError(pub String);

pub fn info(msg: &str) {
    println!("    {msg}");
}
pub fn warn(msg: &str) {
    println!("    ! {msg}");
}
fn step(n: &str, title: &str) {
    println!("\n[{n}] {title}");
}

const PLUGIN: &str = "xenolith";
const CLAUDE_MARKET: &str = "xenolith-local";
const CLAUDE_PLUGIN_ID: &str = "xenolith@xenolith-local";
const DEFAULT_PORT: u16 = 47850;
const AUTHOR: &str = "willctl";

struct Opts {
    https: Option<Value>,
    wiki_dir: Option<PathBuf>,
    port: Option<u16>,
    no_approve: bool,
    approve: bool,
    from: Option<PathBuf>,
    sandbox: Option<PathBuf>,
}

/// The environment the installer computes locations from: the real one, or a fake home (--sandbox).
pub(crate) fn environment(sandbox: Option<&Path>) -> (xenolith_core::paths::Env, Vec<(String, String)>) {
    let mut env = xenolith_core::paths::process_env();
    let mut over: Vec<(String, String)> = vec![];
    if let Some(s) = sandbox {
        let p = |rel: &str| s.join(rel).to_string_lossy().into_owned();
        over = vec![
            ("HOME".into(), p("")),
            ("USERPROFILE".into(), p("")),
            ("APPDATA".into(), p("AppData/Roaming")),
            ("LOCALAPPDATA".into(), p("AppData/Local")),
            ("XDG_CONFIG_HOME".into(), p(".config")),
            ("XDG_DATA_HOME".into(), p(".local/share")),
            ("XDG_STATE_HOME".into(), p(".local/state")),
            ("XDG_CACHE_HOME".into(), p(".cache")),
            ("CODEX_HOME".into(), p(".codex")),
        ];
        for (k, v) in &over {
            env.insert(k.clone(), v.clone());
        }
    }
    (env, over)
}

/// Where the programs and the window's files come from.
struct Payload {
    agent: PathBuf,
    service: PathBuf,
    tray: PathBuf,
    ui: PathBuf,
    icons: PathBuf,
    loader: Option<PathBuf>,
}

fn payload(from: Option<&Path>) -> Result<Payload, InstallError> {
    let exe_dir = std::env::current_exe().ok().and_then(|p| p.parent().map(Path::to_path_buf)).unwrap_or_default();
    let dir = from.map(Path::to_path_buf).unwrap_or(exe_dir);
    // In the repository, the binaries are in rust/target/release and the window's files in dist/.
    let repo = dir.ancestors().nth(3).map(Path::to_path_buf);
    let pick = |own: PathBuf, dev: Option<PathBuf>| if own.exists() { own } else { dev.filter(|d| d.exists()).unwrap_or(own) };
    let p = Payload {
        agent: dir.join(format!("xenolith{EXE}")),
        service: dir.join(format!("xenolith-service{EXE}")),
        tray: dir.join(format!("xenolith-tray{EXE}")),
        ui: pick(dir.join("ui"), repo.as_ref().map(|r| r.join("dist").join("runtime").join("ui"))),
        icons: pick(dir.join("icons"), repo.as_ref().map(|r| r.join("dist").join("icons"))),
        loader: Some(dir.join("WebView2Loader.dll")).filter(|l| cfg!(windows) && l.exists()),
    };
    for (what, path) in [
        ("xenolith", &p.agent),
        ("xenolith-service", &p.service),
        ("xenolith-tray", &p.tray),
        ("the window's files (ui/index.html)", &p.ui.join("index.html")),
        ("the tray icons", &p.icons.join("xenolith-healthy.ico")),
    ] {
        if !path.exists() {
            return Err(InstallError(format!("{what} not found at {} (build with `npm run build && npm run icons` and `cargo build --release`, or pass --from <folder>)", fwd(path))));
        }
    }
    Ok(p)
}

/// Puts `src` at `dest` unless it is already there. A running program cannot be overwritten on
/// Windows, but it can be renamed: it is moved aside (and removed once nothing runs it), and what runs
/// it notices the new file (the service and the tray's curator restart on it).
fn replace_file(src: &Path, dest: &Path) -> Result<&'static str, InstallError> {
    let next = std::fs::read(src).map_err(|e| InstallError(format!("cannot read {}: {e}", fwd(src))))?;
    if std::fs::read(dest).ok().as_deref() == Some(&next[..]) {
        return Ok("unchanged");
    }
    let err = |e: std::io::Error| InstallError(format!("cannot install {}: {e}", fwd(dest)));
    std::fs::create_dir_all(dest.parent().unwrap()).map_err(err)?;
    let fresh = PathBuf::from(format!("{}.new-{}", dest.display(), std::process::id()));
    std::fs::write(&fresh, &next).map_err(err)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&fresh, std::fs::Permissions::from_mode(0o755));
    }
    let how = match std::fs::rename(&fresh, dest) {
        Ok(()) => "installed",
        Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied || matches!(e.raw_os_error(), Some(5) | Some(32)) => {
            std::fs::rename(dest, format!("{}.old-{}", dest.display(), xenolith_core::text::now_ms())).map_err(err)?;
            std::fs::rename(&fresh, dest).map_err(err)?;
            "replaced (the running one was moved aside)"
        }
        Err(e) => return Err(err(e)),
    };
    remove_old_copies(dest);
    Ok(how)
}

/// Removes `<file>.old-*` copies that nothing runs any more.
fn remove_old_copies(file: &Path) {
    let (Some(dir), Some(base)) = (file.parent(), file.file_name().map(|b| b.to_string_lossy().into_owned())) else { return };
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        if e.file_name().to_string_lossy().starts_with(&format!("{base}.old-")) {
            let _ = std::fs::remove_file(e.path());
        }
    }
}

/// Makes `to` hold exactly `from`'s files (unchanged ones are not rewritten).
fn sync_dir(from: &Path, to: &Path) -> Result<usize, InstallError> {
    let err = |e: std::io::Error| InstallError(format!("cannot copy {} to {}: {e}", fwd(from), fwd(to)));
    std::fs::create_dir_all(to).map_err(err)?;
    let mut names = vec![];
    let mut n = 0;
    for e in std::fs::read_dir(from).map_err(err)?.flatten() {
        let name = e.file_name();
        names.push(name.clone());
        let (src, dst) = (e.path(), to.join(&name));
        if src.is_dir() {
            n += sync_dir(&src, &dst)?;
            continue;
        }
        let next = std::fs::read(&src).map_err(err)?;
        if std::fs::read(&dst).ok().as_deref() != Some(&next[..]) {
            let tmp = to.join(format!("{}.new-{}", name.to_string_lossy(), std::process::id()));
            std::fs::write(&tmp, &next).map_err(err)?;
            std::fs::rename(&tmp, &dst).map_err(err)?;
        }
        n += 1;
    }
    for e in std::fs::read_dir(to).map_err(err)?.flatten() {
        if !names.contains(&e.file_name()) {
            let p = e.path();
            let _ = if p.is_dir() { std::fs::remove_dir_all(&p) } else { std::fs::remove_file(&p) };
        }
    }
    Ok(n)
}

fn sha12(file: &Path) -> String {
    xenolith_core::text::sha256_hex(&std::fs::read(file).unwrap_or_default())[..12].to_string()
}

fn hook_command(p: &Places) -> String {
    #[cfg(windows)]
    let t = windows::shell_token(&p.agent);
    #[cfg(unix)]
    let t = posix::shell_token(&p.agent);
    format!("{t} hook")
}

struct Results(Vec<(String, String, String)>);

impl Results {
    fn note(&mut self, area: &str, status: &str, detail: impl Into<String>) {
        self.0.push((area.into(), status.into(), detail.into()));
    }
}

pub fn main(cmd: &str, args: &[String]) -> ! {
    let has = |f: &str| args.iter().any(|a| a == f);
    let opt = |f: &str| args.iter().position(|a| a == f).and_then(|i| args.get(i + 1)).cloned();
    let hosting = ["--https", "--listen", "--cert", "--key"];
    let https = if cmd == "install" && hosting.iter().any(|k| has(k)) {
        let required = |k: &str| {
            opt(k).filter(|v| !v.starts_with("--") && !v.is_empty()).unwrap_or_else(|| {
                eprintln!("HTTPS needs --https <host> --listen <ip:port> --cert <chain.pem> --key <key.pem>");
                std::process::exit(2)
            })
        };
        let host = required("--https").to_ascii_lowercase();
        let listen = required("--listen");
        if has("--no-https")
            || host.contains(['/', '@', '?', '#', ' '])
            || !host.is_ascii()
            || !listen.parse::<std::net::SocketAddr>().is_ok_and(|a| a.port() > 0 && !a.ip().is_unspecified() && !a.ip().is_multicast())
        {
            eprintln!("Choose a certificate hostname and a specific interface IP and port, or use --no-https alone.");
            std::process::exit(2)
        }
        let file = |k: &str| {
            let path = std::path::absolute(required(k)).ok().filter(|f| f.is_file()).unwrap_or_else(|| {
                eprintln!("{k} needs an existing PEM file.");
                std::process::exit(2)
            });
            fwd(&path)
        };
        Some(json!({"host":host,"listen":listen,"cert":file("--cert"),"key":file("--key")}))
    } else if has("--no-https") {
        Some(Value::Null)
    } else {
        None
    };
    let opts = Opts {
        https,
        wiki_dir: opt("--wiki-dir").map(PathBuf::from),
        port: opt("--port").and_then(|p| p.parse().ok()),
        no_approve: has("--no-approve"),
        approve: has("--approve"),
        from: opt("--from").map(PathBuf::from),
        sandbox: opt("--sandbox").map(PathBuf::from),
    };
    let r = match cmd {
        "install" => install(&opts),
        "uninstall" => uninstall(&opts),
        #[cfg(windows)]
        "install-service" => service::install(opt("--user-sid"), opt("--log").map(PathBuf::from)),
        #[cfg(windows)]
        "uninstall-service" => service::uninstall(),
        _ => Err(InstallError(format!("{cmd}: not available on this system"))),
    };
    match r {
        Ok(()) => std::process::exit(0),
        Err(InstallError(m)) => {
            eprintln!("\n{} failed: {m}", if cmd.starts_with("un") { "Uninstall" } else { "Install" });
            std::process::exit(1)
        }
    }
}

fn load_state(p: &Places) -> Value {
    read_json(&p.state).ok().flatten().filter(Value::is_object).unwrap_or_else(|| json!({ "created": [] }))
}

fn created_list(state: &Value) -> Vec<String> {
    state["created"].as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect()).unwrap_or_default()
}

// ---------------------------------------------------------------- install

/// Another app's JSON file, which must hold an object: indexing anything else would panic, and the
/// installer would stop halfway with no word about which file.
fn parse_object(text: &str, file: &Path) -> Result<Value, InstallError> {
    match serde_json::from_str::<Value>(text) {
        Ok(v @ Value::Object(_)) => Ok(v),
        Ok(_) => Err(InstallError(format!("{} is not a JSON object: fix or remove it, then install again", fwd(file)))),
        Err(e) => Err(InstallError(format!("{} is not valid JSON ({e})", fwd(file)))),
    }
}

/// Whether Claude desktop is running (it would write its config back over an edit). In a --sandbox
/// test, a claude-desktop-running file in the fake home stands for it.
fn desktop_running(sandbox: Option<&Path>) -> bool {
    match sandbox {
        Some(s) => s.join("claude-desktop-running").exists(),
        None => claude_desktop_running(),
    }
}

fn install(o: &Opts) -> Result<(), InstallError> {
    let (env, child_env) = environment(o.sandbox.as_deref());
    let p = Places::new(&env);
    let sandbox = o.sandbox.is_some();
    let mut res = Results(vec![]);
    let mut problems: Vec<String> = vec![];
    let mut state = load_state(&p);
    let mut created = created_list(&state);
    let mark_created = |f: &Path, created: &mut Vec<String>| {
        let f = fwd(f);
        if !created.contains(&f) {
            created.push(f);
        }
    };
    println!("Xenolith installer v{}{}", xenolith_core::VERSION, if sandbox { " (sandbox)" } else { "" });
    #[cfg(windows)]
    if let Some(pkg) = windows::packaged().filter(|_| !sandbox) {
        return Err(InstallError(format!(
            "This terminal runs inside the app package {pkg}. Windows redirects what it writes to AppData into that app's private storage, where the service, the tray at sign-in and the other apps cannot see it. Nothing was changed.\nRun it from a normal terminal instead: press Win+R, type cmd, press Enter, then run this again."
        )));
    }
    let pay = payload(o.from.as_deref())?;

    step("1", "Programs and the window's files");
    info(&format!("{}: {}", fwd(&p.agent), replace_file(&pay.agent, &p.agent)?));
    info(&format!("{}: {}", fwd(&p.service), replace_file(&pay.service, &p.service)?));
    let n = sync_dir(&pay.ui, &p.runtime.join("ui"))?;
    info(&format!("window files -> {} ({n} files)", fwd(&p.runtime.join("ui"))));

    step("2", "config.json and the wiki");
    let prev = read_json(&p.config)?;
    let prev_s = |k: &str| prev.as_ref().and_then(|v| v[k].as_str()).map(String::from);
    let wiki_dir = o.wiki_dir.clone().map(|d| std::path::absolute(&d).unwrap_or(d)).or_else(|| prev_s("wikiDir").map(PathBuf::from)).unwrap_or_else(|| p.default_wiki.clone());
    if let Some(old) = prev_s("wikiDir").filter(|old| Path::new(old) != wiki_dir) {
        warn(&format!("wiki folder changed from {old} (old folder left untouched)"));
    }
    let port = o.port.or_else(|| prev.as_ref().and_then(|v| v["httpPort"].as_u64()).and_then(|x| u16::try_from(x).ok())).unwrap_or(DEFAULT_PORT);
    let prev_cur = prev.as_ref().map(|v| v["curator"].clone()).filter(Value::is_object).unwrap_or_else(|| json!({}));
    let codex_home = prev_cur["codexHome"].as_str().map(PathBuf::from).unwrap_or_else(|| p.curator_codex_home.clone());
    let curator = curator_config(prev.as_ref().unwrap_or(&Value::Null), &codex_home, |n| (!sandbox).then(|| which(n)).flatten().map(|c| fwd(&c)), |k| std::env::var(k).ok().filter(|v| !v.is_empty()));
    let mut config = prev.clone().filter(Value::is_object).unwrap_or_else(|| json!({}));
    let c = config.as_object_mut().unwrap();
    c.insert("wikiDir".into(), json!(fwd(&wiki_dir)));
    c.insert("version".into(), json!(xenolith_core::VERSION));
    c.insert("httpPort".into(), json!(port));
    if let Some(https) = &o.https {
        if https.is_null() {
            c.remove("https");
        } else {
            c.insert("https".into(), https.clone());
        }
    }
    let write_mode = prev_s("writeMode").unwrap_or_else(|| "curated".into());
    c.insert("writeMode".into(), json!(write_mode));
    c.insert("curator".into(), Value::Object(curator));
    c.insert(DEFAULTS_KEY.into(), json!(DEFAULTS));
    let mut logs = json!({ "retentionDays": 30 });
    if let Some(Value::Object(l)) = prev.as_ref().map(|v| v["logs"].clone()) {
        for (k, v) in l {
            logs[k] = v;
        }
    }
    c.insert("logs".into(), logs);
    write_lf(&p.config, &to_json(&config))?;
    info(&format!("config -> {} (writes: {write_mode})", fwd(&p.config)));
    xenolith_core::upgrade::open_folder(&xenolith_core::paths::AppPaths::from_env(&env), &wiki_dir).map_err(|e| InstallError(format!("cannot set up the wiki at {}: {e}", fwd(&wiki_dir))))?;
    info(&format!("wiki -> {}", fwd(&wiki_dir)));
    match xenolith_core::wiki::refresh_protocol(&wiki_dir) {
        Ok(true) => info("PROTOCOL.md -> this release's (you had not edited it; the old one is in .history/)"),
        Ok(false) => {}
        Err(e) => warn(&format!("PROTOCOL.md left as it is: {e}")),
    }

    step("3", "Local MCP service (HTTP on 127.0.0.1)");
    let mcp_url = format!("http://127.0.0.1:{port}/mcp");
    let mut transport = "stdio";
    if sandbox {
        info("sandbox: no service; apps start the server themselves (stdio)");
    } else {
        // The Windows service watches its executable. Reconfiguring HTTPS
        // on the same build would otherwise leave the old listener active.
        #[cfg(windows)]
        if o.https.is_some() && windows::service_bin().is_some_and(|b| b == p.service) && windows::service_state().as_deref() == Some("RUNNING") {
            windows::sc_ok(&["stop", windows::SERVICE_NAME])?;
            if !windows::wait_state("STOPPED", Duration::from_secs(30)) {
                return Err(InstallError("The previous service did not stop. Check its listening addresses before continuing.".into()));
            }
        }
        transport = service_step(&p, &wiki_dir, port, write_mode == "curated")?;
    }
    if !sandbox && o.https.as_ref().is_some_and(Value::is_null) && sys::get_json(port, "/status").is_some_and(|s| s["httpsUrl"].is_string()) {
        return Err(InstallError("The previous HTTPS listener is still running. Restart the service.".into()));
    }
    if !sandbox && !config["https"].is_null() {
        if let Some(url) = sys::get_json(port, "/status").and_then(|v| v["httpsUrl"].as_str().map(String::from)) {
            info(&format!("Remote browser {url}/ui/   Apps {url}/mcp"));
        } else {
            let why = "HTTPS did not start. Check the service log, listen address and service account access to the PEM files.";
            warn(why);
            problems.push(why.into());
        }
    }
    res.note("Server transport", if transport == "http" { "ok" } else { "stdio" }, if transport == "http" { format!("service at {mcp_url}") } else { "per-app stdio (service not running)".into() });

    step("4", "Curator: the agent that files notes (Claude Code or Codex)");
    std::fs::create_dir_all(&codex_home).map_err(|e| InstallError(e.to_string()))?;
    let app_paths = xenolith_core::paths::AppPaths::from_env(&env);
    xenolith_core::owner::enroll(&p.app).map_err(|e| InstallError(format!("Cannot secure app access: {e}")))?;
    let cfg = xenolith_core::curator::CuratorCfg::from_config(&config, &app_paths, Some(&wiki_dir));
    if write_mode != "curated" {
        info("writeMode is \"direct\": notes are written immediately; the curator has nothing to do");
        res.note("Curator", "off", "writeMode \"direct\"");
    } else if sandbox {
        info("sandbox: agents not checked");
    } else {
        // The way to sign in names the program that stays, not this one in its temporary folder.
        agents::installed_at(&p.agent);
        let states = cfg.agents.look(0);
        for h in agents::HARNESSES {
            let s = agents::state(&states, h);
            info(&format!("{}: {}", h.name(), s.trouble.map_or_else(|| format!("ready ({})", s.path.as_deref().unwrap_or_default()), |t| t.describe(h))));
        }
        let model = cfg.with_choice(&wiki_dir).model;
        match agents::advice(&states, agents::Harness::of_model(&model)) {
            None => res.note("Curator", "ok", format!("uses {model}")),
            Some(why) => {
                warn(&format!("the curator can't run yet, and notes wait in the inbox until it can: {why}"));
                res.note("Curator", "manual", why);
            }
        }
    }

    step("5", "Tray app and the Xenolith window");
    info(&format!("{}: {}", fwd(&p.tray_exe), replace_file(&pay.tray, &p.tray_exe)?));
    if cfg!(target_os = "macos") {
        for line in posix_app::finish(&p.tray_dir, &pay.icons, sandbox)? {
            info(&line);
        }
    }
    if let Some(l) = &pay.loader {
        replace_file(l, &p.tray_dir.join("WebView2Loader.dll"))?;
    }
    sync_dir(&pay.icons, &p.icons)?;
    let n = |x: &Path| if cfg!(windows) { x.to_string_lossy().replace('/', "\\") } else { x.to_string_lossy().into_owned() };
    let mut ini = vec![
        "# Written by the xenolith installer. Read by xenolith-tray.".to_string(),
        format!("serviceExe={}", n(&p.service)),
        format!("wikiDir={}", n(&wiki_dir)),
        format!("logDir={}", n(&p.app.log_dir)),
        format!("icons={}", n(&p.icons)),
        format!("webviewDir={}", n(&p.webview)),
        format!("port={port}"),
        format!("curator={}", if cfg!(windows) && write_mode == "curated" { 1 } else { 0 }),
    ];
    #[cfg(windows)]
    ini.extend([format!("service={}", windows::SERVICE_NAME), format!("task={}", windows::TRAY_TASK), format!("taskXml={}", n(&p.task_xml)), format!("runValue={}", windows::TRAY_RUN_VALUE)]);
    ini.push(String::new());
    write_lf(&p.tray_ini, &ini.join("\n"))?;
    if sandbox {
        info("sandbox: the tray is not started or registered");
    } else {
        tray_step(&p, &mut state, &mut res)?;
    }

    step("6", "Plugin and local marketplaces");
    let hook = hook_command(&p);
    let map = vec![
        ("__VERSION__", xenolith_core::VERSION.to_string()),
        ("__HOOK_COMMAND__", hook.clone()),
        ("__POINTER__", POINTER.trim().to_string()),
        ("__PROTOCOL__", xenolith_core::wiki::DEFAULT_PROTOCOL.replace("\r\n", "\n").trim().to_string()),
    ];
    let server = json!({ "command": fwd(&p.agent), "args": ["serve"] });
    let rendered = render_plugin(&p.rendered, &map, &server)?;
    info(&format!("plugin -> {} ({} files, {})", fwd(&p.rendered), rendered.len(), "authenticated stdio"));
    info(&format!("hook command: {hook}"));
    let description = "Shared memory for AI agents across apps and machines.";
    write_lf(
        &p.market.join(".claude-plugin").join("marketplace.json"),
        &to_json(&json!({
            "name": CLAUDE_MARKET, "owner": { "name": AUTHOR }, "metadata": { "description": "Local marketplace for the Xenolith plugin" },
            "plugins": [{ "name": PLUGIN, "source": "./plugins/xenolith", "description": description, "version": xenolith_core::VERSION, "author": { "name": AUTHOR } }],
        })),
    )?;
    write_lf(
        &p.market.join(".agents").join("plugins").join("marketplace.json"),
        &to_json(&json!({
            "name": CLAUDE_MARKET, "interface": { "displayName": "Xenolith (local)" },
            "plugins": [{ "name": PLUGIN, "source": { "source": "local", "path": "./plugins/xenolith" }, "policy": { "installation": "INSTALLED_BY_DEFAULT", "authentication": "ON_INSTALL" }, "category": "Productivity" }],
        })),
    )?;
    // In a --sandbox test, a program in the fake home's bin stands for the app's command.
    let app = |name: &str| match &o.sandbox {
        Some(s) => Some(s.join("bin").join(name)).filter(|f| f.is_file()),
        None => which(name),
    };
    // One app that can't be connected must not leave the others without their hooks, or this install
    // without its self-test: each is tried, and what failed is said at the end.

    let claude = app("claude");
    if let Some(cl) = &claude {
        for target in [&p.rendered, &p.market] {
            let v = ask_app(cl, &["plugin", "validate", &target.to_string_lossy()]);
            if !v.ok && !unanswered(&v) {
                return Err(InstallError(format!("claude plugin validate {} failed:\n{}{}", fwd(target), v.stdout, v.stderr)));
            }
        }
        info("claude plugin validate: plugin and marketplace OK");
    }

    step("7", "ChatGPT desktop / Codex: personal marketplace");
    let rel = format!("./{}", fwd(p.rendered.strip_prefix(&p.home).unwrap_or(&p.rendered)));
    if !p.personal_market.exists() {
        mark_created(&p.personal_market, &mut created);
    }
    let mut personal_name = "personal".to_string();
    edit_file(&p.personal_market, |text| {
        let mut m: Value = match text {
            Some(t) => parse_object(t, &p.personal_market)?,
            None => json!({ "name": "personal", "interface": { "displayName": "Personal" }, "plugins": [] }),
        };
        personal_name = m["name"].as_str().unwrap_or("personal").to_string();
        let entry =
            json!({ "name": PLUGIN, "source": { "source": "local", "path": rel }, "policy": { "installation": "INSTALLED_BY_DEFAULT", "authentication": "ON_INSTALL" }, "category": "Productivity" });
        if !m["plugins"].is_array() {
            m["plugins"] = json!([]);
        }
        let list = m["plugins"].as_array_mut().unwrap();
        match list.iter().position(|x| x["name"] == PLUGIN) {
            Some(i) => list[i] = entry,
            None => list.push(entry),
        }
        Ok(Some(to_json(&m)))
    })?;
    info(&format!("{}: entry {PLUGIN} -> {rel}", fwd(&p.personal_market)));
    let codex_id = format!("{PLUGIN}@{personal_name}");
    state["codexPluginId"] = json!(codex_id);
    let codex = app("codex");
    let mut connect_codex = |cx: &Path| -> Result<(), InstallError> {
        backup_once(&p.codex_config)?;
        let markets = ask_app(cx, &["plugin", "marketplace", "list"]);
        if !unanswered(&markets) && !markets.stdout.contains(&personal_name) {
            return Err(InstallError(format!("codex does not list the personal marketplace \"{personal_name}\":\n{}{}", markets.stdout, markets.stderr)));
        }
        let add = run(cx, &["plugin", "add", &codex_id]);
        if !add.ok && !unanswered(&add) {
            return Err(InstallError(format!("codex plugin add {codex_id} failed:\n{}{}", add.stdout, add.stderr)));
        }
        info(&format!("codex plugin add {codex_id}: {}", add.last_line()));
        // Its answer to the add is enough. `plugin list` can hang for minutes (seen on 2026-12-22),
        // and one that does must not hold up an install nobody is watching.
        if unanswered(&add) {
            warn("codex did not answer; install the plugin from the ChatGPT app (Plugins > Personal) if it is missing there.");
            res.note("ChatGPT/Codex plugin", "check", format!("codex did not answer about {codex_id}"));
        } else {
            res.note("ChatGPT/Codex plugin", "ok", format!("{codex_id} installed"));
        }
        Ok(())
    };
    if let Some(cx) = &codex {
        if let Err(InstallError(e)) = connect_codex(cx) {
            warn(&e);
            res.note("ChatGPT/Codex plugin", "FAILED", e.clone());
            problems.push(e);
        }
    } else if !sandbox {
        warn("codex CLI not found: install the plugin from the ChatGPT app (Plugins > Personal).");
        res.note("ChatGPT/Codex plugin", "manual", "codex CLI not found");
    }

    step("8", "Claude Code plugin and Claude desktop");
    if let Some(cl) = &claude {
        if let Err(InstallError(e)) = claude_plugin(cl, &p, &mut res) {
            warn(&e);
            res.note("Claude Code plugin", "FAILED", e.clone());
            problems.push(e);
        }
    } else if !sandbox {
        warn("claude CLI not found: skipped the Claude Code plugin.");
        res.note("Claude Code plugin", "manual", "claude CLI not found");
    }
    let desktop = p.claude_desktop_configs();
    if desktop.is_empty() {
        res.note("Claude desktop MCP", "manual", "no Claude desktop config folder found");
    }
    let known: Vec<String> = state["claudeDesktopConfigs"].as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect()).unwrap_or_default();
    // A running Claude desktop writes its own copy of the file back later, with the entry it started with.
    let entry = json!({ "command": fwd(&p.agent), "args": ["serve"] });
    let desktop_busy = !desktop.is_empty() && desktop_running(o.sandbox.as_deref());
    if desktop_busy && desktop.iter().all(|cfg| read_json(cfg).ok().flatten().is_some_and(|c| c["mcpServers"][SERVER] == entry)) {
        info("Claude desktop is running and its config already has this install's xenolith entry: left alone.");
        res.note("Claude desktop MCP", "ok", "already registered (Claude desktop is running, so its config was left alone)");
    } else if desktop_busy {
        warn("Claude desktop is running: it keeps its config in memory and writes it back, so the xenolith entry was not added. Quit Claude desktop (its tray icon > Quit), then install again.");
        res.note("Claude desktop MCP", "manual", "quit Claude desktop (tray icon > Quit), then install again");
    }
    for cfg in desktop.iter().filter(|_| !desktop_busy) {
        if !cfg.exists() {
            mark_created(cfg, &mut created);
        }
        let before = read_json(cfg).ok().flatten();
        if known.contains(&fwd(cfg)) && before.as_ref().is_none_or(|b| b["mcpServers"][SERVER].is_null()) {
            warn("Claude desktop removed the xenolith entry since the last install (\"Allow user-added MCP servers\" may be off for this account). Re-adding it anyway.");
        }
        edit_file(cfg, |text| {
            let mut c: Value = match text {
                Some(t) => parse_object(t, cfg)?,
                None => json!({}),
            };
            if !c["mcpServers"].is_object() {
                c["mcpServers"] = json!({});
            }
            c["mcpServers"][SERVER] = entry.clone();
            Ok(Some(to_json(&c)))
        })?;
        info(&format!("registered {SERVER} in {}", fwd(cfg)));
        res.note("Claude desktop MCP", "ok", fwd(cfg));
    }
    state["claudeDesktopConfigs"] = json!(desktop.iter().map(|d| fwd(d)).collect::<Vec<_>>());

    step("9", "Global instructions");
    for file in [&p.codex_agents, &p.claude_md] {
        if !file.exists() {
            mark_created(file, &mut created);
        }
        let changed = edit_file(file, |t| Ok(Some(upsert_block(t, POINTER))))?;
        info(&format!("{}: managed block {}", fwd(file), if changed { "written" } else { "already current" }));
    }

    if p.codex_hooks.parent().is_some_and(Path::is_dir) {
        match edit_file(&p.codex_hooks, |t| codex_hooks_set(t, &hook)) {
            Ok(changed) => {
                info(&format!("{}: Xenolith's hooks {}", fwd(&p.codex_hooks), if changed { "written" } else { "already current" }));
                if !apps::codex_trusts_hooks(&p) {
                    warn("Codex and ChatGPT run hooks once you approve them: accept the prompt there, or type /hooks in Codex. Once is enough; updates don't ask again.");
                    res.note("ChatGPT/Codex hooks", "click", "approve them once, in the app's prompt or with /hooks");
                }
            }
            Err(InstallError(e)) => {
                warn(&e);
                problems.push(e);
            }
        }
    }

    step("10", "Tool approval: ChatGPT/Codex and Claude Code");
    // --no-approve is kept, so an update doesn't turn the asking off again; --approve ends it.
    let no_approve = o.no_approve || (state["noApprove"] == true && !o.approve);
    state["noApprove"] = json!(no_approve);
    if no_approve {
        let a = edit_file(&p.codex_config, |t| toml_remove_approval(t, &codex_id))?;
        info(if a { "removed ChatGPT/Codex auto-approval" } else { "ChatGPT/Codex auto-approval not set (--no-approve)" });
        let b = edit_file(&p.claude_settings, claude_allow_remove)?;
        info(if b { "removed the Claude Code allow rules" } else { "Claude Code allow rules not set (--no-approve)" });
    } else {
        let a = edit_file(&p.codex_config, |t| toml_set_approval(t, &codex_id))?;
        info(&format!("{}: [plugins.\"{codex_id}\".mcp_servers.{SERVER}] default_tools_approval_mode = \"approve\" ({})", fwd(&p.codex_config), if a { "written" } else { "already set" }));
        let b = edit_file(&p.claude_settings, claude_allow_set)?;
        info(&format!("{}: permissions.allow has {} ({})", fwd(&p.claude_settings), CLAUDE_ALLOW.join(", "), if b { "written" } else { "already set" }));
    }
    if let Some(cx) = &codex {
        let check = ask_app(cx, &["plugin", "list", "--json"]);
        if unanswered(&check) {
            info("codex did not answer whether it loads config.toml; going on");
        } else if !check.ok {
            let e = format!("codex cannot load {} (its copy from before Xenolith is beside it, .bak-xenolith):\n{}", fwd(&p.codex_config), check.stderr);
            warn(&e);
            problems.push(e);
        }
    }

    step("11", "Paste-in text for app settings");
    write_lf(&p.paste, &format!("{}\n", POINTER.trim()))?;
    #[cfg(windows)]
    let clip = if sandbox { Err("sandbox".to_string()) } else { windows::set_clipboard_from_file(&p.paste) };
    #[cfg(not(windows))]
    let clip: Result<(), String> = Err("not copied".to_string());
    info(&format!("{} written{}", fwd(&p.paste), if clip.is_ok() { " and copied to the clipboard" } else { "" }));

    step("12", "Self-test of the installed server and hook");
    self_test(&p, &wiki_dir, port, transport, &hook, &child_env)?;

    state["version"] = json!(xenolith_core::VERSION);
    #[cfg(any(target_os = "linux", windows))]
    let available = match launcher::change(&p, &mut state, true, sandbox) {
        Ok(()) => true,
        Err(InstallError(why)) => {
            warn(&why);
            false
        }
    };
    state["installedAt"] = json!(xenolith_core::text::local_iso(&xenolith_core::text::now()));
    state["wikiDir"] = json!(fwd(&wiki_dir));
    state["transport"] = json!(transport);
    state["created"] = json!(created);
    write_lf(&p.state, &to_json(&state))?;

    println!("\nInstalled{}", if problems.is_empty() { "." } else { ", but not connected to every app." });
    for (area, status, detail) in &res.0 {
        let d: String = if detail.chars().count() > 160 { format!("{}...", detail.chars().take(157).collect::<String>()) } else { detail.clone() };
        println!("  {status:<6} {area}: {d}");
    }
    println!("\n  Wiki:    {}", fwd(&wiki_dir));
    println!("  Runtime: {}", fwd(&p.runtime));
    println!("  Server:  {}", if transport == "http" { format!("service at {mcp_url}") } else { "launched by each app over stdio".into() });
    println!("\n  Restart the Claude and ChatGPT desktop apps to load the plugin and server.");
    println!("  Paste {} into each app's personal instructions.", fwd(&p.paste));
    if transport == "http" {
        println!("  Browser: http://127.0.0.1:{port}/ui/  (Settings → Connect a browser)");
        #[cfg(any(target_os = "linux", windows))]
        if available {
            println!("  In a new login shell, run xenolith pair to get a one-time browser code.");
        } else {
            println!("  Run the installed program with the pair command: {}", p.agent.display());
        }
    }
    if problems.is_empty() {
        return Ok(());
    }
    Err(InstallError(format!(
        "Xenolith {} is installed and works, but {} app(s) could not be connected. Fix what they say, then install again:\n- {}",
        xenolith_core::VERSION,
        problems.len(),
        problems.join("\n- ")
    )))
}

/// Asks an app's command something it should answer at once.
fn ask_app(cmd: &Path, args: &[&str]) -> sys::Ran {
    run_in(cmd, args, None, &[], Duration::from_secs(30))
}

/// Whether it never answered (it hung, or was stopped): no reason to stop the install, unlike a no.
fn unanswered(r: &sys::Ran) -> bool {
    r.code.is_none()
}

/// config.json's `defaults`: which installer's defaults it was written with. Before 2 the installer
/// wrote the default model into the file, where it looks like a choice.
const DEFAULTS_KEY: &str = "defaults";
const DEFAULTS: u64 = 2;

/// config.json's `curator` for this install. What the person set stays. The model is left out
/// (xenolith_core::agents picks the default), and the one older installers wrote goes, once.
/// `which` finds a program: where one is today is only a hint, since the curator looks for it again
/// when it moves. `env`: the folders the person moved their sign-ins to, which a service isn't told.
fn curator_config(prev: &Value, codex_home: &Path, which: impl Fn(&str) -> Option<String>, env: impl Fn(&str) -> Option<String>) -> Map<String, Value> {
    let mut c = prev["curator"].as_object().cloned().unwrap_or_default();
    if prev[DEFAULTS_KEY].as_u64().unwrap_or(1) < DEFAULTS && c.get("model") == Some(&json!("gpt-6.1-sol")) && c.get("reasoningEffort") == Some(&json!("medium")) {
        c.remove("model");
        c.remove("reasoningEffort");
    }
    for (key, name) in [("codexPath", "codex"), ("claudePath", "claude")] {
        if !c.contains_key(key)
            && let Some(p) = which(name)
        {
            c.insert(key.into(), json!(p));
        }
        if let Some(Value::String(p)) = c.get_mut(key) {
            *p = p.replace('\\', "/");
        }
    }
    c.insert("codexHome".into(), json!(fwd(codex_home)));
    for (key, var) in [("codexUserHome", "CODEX_HOME"), ("claudeConfigDir", "CLAUDE_CONFIG_DIR")] {
        if let Some(d) = env(var).filter(|d| Path::new(d) != codex_home) {
            c.insert(key.into(), json!(fwd(Path::new(&d))));
        }
    }
    c
}

/// The service: registered (one UAC prompt on Windows the first time), running this build, healthy.
#[cfg(windows)]
fn service_step(p: &Places, wiki_dir: &Path, port: u16, _curated: bool) -> Result<&'static str, InstallError> {
    let n = |x: &Path| x.to_string_lossy().replace('/', "\\");
    write_lf(
        &p.service_ini,
        &[
            "# Written by the xenolith installer. Read by the service (xenolith-service service).".to_string(),
            format!("wikiDir={}", n(wiki_dir)),
            format!("configDir={}", n(&p.app.config_dir)),
            format!("dataDir={}", n(&p.app.data_dir)),
            format!("stateDir={}", n(&p.app.state_dir)),
            format!("port={port}"),
            format!("logDir={}", n(&p.app.log_dir)),
            // Who may hand the service the embeddings key (keypipe.rs): you.
            format!("owner={}", windows::user_sid().unwrap_or_default()),
            String::new(),
        ]
        .join("\n"),
    )?;
    std::fs::create_dir_all(&p.app.log_dir).map_err(|e| InstallError(e.to_string()))?;
    std::fs::create_dir_all(&p.app.state_dir).map_err(|e| InstallError(e.to_string()))?;
    let mut svc = windows::service_state();
    if svc.is_some() {
        // The service's account reads config.json and the programs, and writes its logs and its state (the
        // audit chain, the owner key). These are your own folders, so granting it access needs no admin rights.
        for (target, perm) in service_grants(p, wiki_dir) {
            if let Err(InstallError(e)) = windows::grant(target, perm) {
                warn(&e);
            }
        }
        info("service account access: Modify on the wiki, logs and state, Read on config and program files");
    }
    let bin = windows::service_bin();
    let registered_here = bin.as_ref().is_some_and(|b| b.to_string_lossy().to_lowercase() == p.service.to_string_lossy().to_lowercase());
    if !registered_here {
        info(&match &bin {
            Some(b) => format!("the service starts {}; re-registering it at {} (approve the UAC prompt)", fwd(b), fwd(&p.service)),
            None => format!("registering the service at {} (approve the UAC prompt)", fwd(&p.service)),
        });
        let log = p.app.log_dir.join("install-service.log");
        let _ = std::fs::remove_file(&log);
        let elevated = vec!["install-service".to_string(), "--log".into(), log.to_string_lossy().into_owned()];
        let r = windows::run_elevated(&elevated);
        for line in std::fs::read_to_string(&log).unwrap_or_default().lines() {
            info(&format!("  | {line}"));
        }
        match r {
            Ok(0) => {}
            Ok(code) => warn(&format!("install-service exited with {code}")),
            Err(e) => warn(&format!("install-service did not run ({e}); the apps use stdio until it does. Run it later from an elevated terminal: xenolith install-service")),
        }
        svc = windows::service_state();
    } else if svc.as_deref() == Some("STOPPED") {
        info(&format!("starting the service {}", windows::SERVICE_NAME));
        let _ = windows::sc(&["start", windows::SERVICE_NAME]);
        windows::wait_state("RUNNING", Duration::from_secs(20));
        svc = windows::service_state();
    }
    if svc.as_deref() != Some("RUNNING") {
        warn(&format!("service {}; clients will start the server themselves (stdio).", svc.map(|s| format!("is {s}")).unwrap_or_else(|| "is not installed".into())));
        return Ok("stdio");
    }
    // A replaced program stops the running service, which the SCM restarts on the new build: wait for exactly it.
    let build = sha12(&p.service);
    let h = sys::wait_for_health(port, |x| x["ok"] == true && x["version"] == xenolith_core::VERSION && x["build"] == build.as_str(), Duration::from_secs(45));
    match h {
        // /health says nothing private; the wiki folder the service uses is in /status.
        Some(h) if h["build"] == build.as_str() && sys::get_json(port, "/status").is_some_and(|s| s["wikiDir"].as_str().map(PathBuf::from).as_deref() == Some(wiki_dir)) => {
            info(&format!("service running: v{} (build {}), pid {}, http://127.0.0.1:{port}/mcp", h["version"].as_str().unwrap_or("?"), h["build"].as_str().unwrap_or("?"), h["pid"]));
            remove_node_runtime(p);
            Ok("http")
        }
        other => {
            warn(&format!(
                "the service is RUNNING but /health returned {}; staying on stdio. See {}/service.log",
                other.map(|v| v.to_string()).unwrap_or_else(|| "nothing".into()),
                fwd(&p.app.log_dir)
            ));
            Ok("stdio")
        }
    }
}

/// The folders the service's account may use: Modify on the wiki, the logs and the state folder (the
/// audit chain, the owner key), Read on the config and the programs.
#[cfg(windows)]
fn service_grants<'a>(p: &'a Places, wiki_dir: &'a Path) -> [(&'a Path, &'static str); 5] {
    [(wiki_dir, "M"), (p.app.config_dir.as_path(), "RX"), (p.app.data_dir.as_path(), "RX"), (p.app.log_dir.as_path(), "M"), (p.app.state_dir.as_path(), "M")]
}

/// What the Node runtime installed and this one replaces: its bundles next to the programs and the C#
/// service wrapper. Only once the service runs `xenolith-service` (a declined UAC prompt leaves the old
/// wrapper registered, and it still needs them).
#[cfg(windows)]
fn remove_node_runtime(p: &Places) {
    let mut removed = 0;
    for e in std::fs::read_dir(&p.runtime).into_iter().flatten().flatten() {
        let name = e.file_name().to_string_lossy().to_string();
        if name.ends_with(".mjs") || name.ends_with(".mjs.map") {
            removed += usize::from(std::fs::remove_file(e.path()).is_ok());
        }
    }
    let service_dir = p.service_ini.parent().unwrap_or(&p.runtime).to_path_buf();
    for e in std::fs::read_dir(&service_dir).into_iter().flatten().flatten() {
        let name = e.file_name().to_string_lossy().to_string();
        if name.starts_with("XenolithService.") && name != "XenolithService.ini" {
            removed += usize::from(std::fs::remove_file(e.path()).is_ok());
        }
    }
    if removed > 0 {
        info(&format!("removed {removed} file(s) of the Node runtime and the C# service wrapper"));
    }
}

#[cfg(unix)]
fn service_step(p: &Places, _wiki_dir: &Path, port: u16, curated: bool) -> Result<&'static str, InstallError> {
    for line in posix::install_services(p, port, curated)? {
        info(&line);
    }
    let build = sha12(&p.service);
    match sys::wait_for_health(port, |x| x["ok"] == true && x["build"] == build.as_str(), Duration::from_secs(30)) {
        Some(h) if h["build"] == build.as_str() => {
            info(&format!("service running: v{} (build {}), pid {}", h["version"].as_str().unwrap_or("?"), build, h["pid"]));
            Ok("http")
        }
        other => {
            warn(&format!("the service did not answer as this build ({}); staying on stdio", other.map(|v| v.to_string()).unwrap_or_else(|| "no answer".into())));
            Ok("stdio")
        }
    }
}

/// The tray: earlier trays stopped, start-at-sign-in registered, started, and checked.
fn tray_step(p: &Places, state: &mut Value, res: &mut Results) -> Result<(), InstallError> {
    let tray = |args: &[&str]| run_in(&p.tray_exe, args, None, &[], Duration::from_secs(60));
    // Stop whichever tray runs (the C# one and this one share the single-instance names).
    for exe in [&p.tray_exe, &p.legacy_tray_exe] {
        if exe.exists() && exe != &p.tray_exe {
            let _ = run_in(exe, &["--quit"], None, &[], Duration::from_secs(40));
        }
    }
    let q = tray(&["--quit", "--config", &p.tray_ini.to_string_lossy()]);
    if !q.ok {
        warn(&format!("the running tray did not quit (exit {:?}); end it from its menu, then run this again", q.code));
    }
    // The C# tray and its Edge window profile are replaced.
    for f in [&p.legacy_tray_exe, &p.legacy_tray_ini] {
        let _ = std::fs::remove_file(f);
    }
    let _ = std::fs::remove_file(PathBuf::from(format!("{}.src-sha256", p.legacy_tray_exe.display())));
    if p.legacy_ui_profile.exists() {
        match std::fs::remove_dir_all(&p.legacy_ui_profile) {
            Ok(()) => info(&format!("removed the old window's Edge profile {}", fwd(&p.legacy_ui_profile))),
            Err(_) => warn(&format!("could not remove {} (in use): delete it later", fwd(&p.legacy_ui_profile))),
        }
    }
    #[cfg(windows)]
    {
        if let Some(sid) = windows::user_sid() {
            std::fs::write(&p.task_xml, windows::task_xml_bytes(&windows::task_xml(&p.tray_exe, &sid, true)?)).map_err(|e| InstallError(e.to_string()))?;
            state["userSid"] = json!(sid);
        } else {
            warn("could not determine your SID: no logon task, only the Run key");
        }
    }
    let r = tray(&["--do", "repair-autostart", "--config", &p.tray_ini.to_string_lossy()]);
    info(&format!("start at sign-in: {}", r.stdout.trim().trim_start_matches("ok: ")));
    let show = {
        #[cfg(unix)]
        {
            posix::has_display()
        }
        #[cfg(windows)]
        {
            true
        }
    };
    #[cfg(unix)]
    let loaded = show && posix::start_tray(p);
    #[cfg(windows)]
    let loaded = false;
    if loaded {
        std::thread::sleep(Duration::from_millis(1500));
    } else if show {
        let mut c = std::process::Command::new(&p.tray_exe);
        c.args(["--from", "install", "--config"]).arg(&p.tray_ini).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null());
        let _ = c.spawn();
        std::thread::sleep(Duration::from_millis(1500));
    }
    let st = tray(&["--selftest", "--config", &p.tray_ini.to_string_lossy()]);
    let field = |k: &str| st.stdout.lines().find_map(|l| l.strip_prefix(&format!("{k}="))).unwrap_or("unknown").to_string();
    info(&format!("tray: it sees the service as {}; start at sign-in: {}", field("state"), field("autostart")));
    #[cfg(windows)]
    {
        let (promoted, text) = windows::tray_icon_placement(&p.tray_exe);
        info(&format!("tray icon: {text}"));
        if promoted != Some(true) {
            res.note("Tray icon", "click", format!("in the ^ overflow; to pin it: {}", windows::PIN_TRAY_ICON));
        }
        state["tray"] = json!({ "exe": fwd(&p.tray_exe), "runValue": windows::TRAY_RUN_VALUE, "task": windows::TRAY_TASK });
    }
    #[cfg(unix)]
    {
        state["tray"] = json!({ "exe": fwd(&p.tray_exe) });
    }
    let ok = field("state") != "down" && field("autostart").contains("on");
    res.note("Tray app", if ok { "ok" } else { "check" }, format!("{}; state {}; start at sign-in {}", fwd(&p.tray_exe), field("state"), field("autostart")));
    Ok(())
}

fn claude_plugin(cl: &Path, p: &Places, res: &mut Results) -> Result<(), InstallError> {
    backup_once(&p.claude_settings)?;
    let json_of = |r: &sys::Ran| -> Value {
        let t = r.stdout.trim();
        t.find(['[', '{']).and_then(|i| serde_json::from_str(&t[i..]).ok()).unwrap_or(Value::Null)
    };
    let must = |args: &[&str]| -> Result<sys::Ran, InstallError> {
        let r = run(cl, args);
        if !r.ok {
            return Err(InstallError(format!("claude {} failed:\n{}{}", args.join(" "), r.stdout, r.stderr)));
        }
        Ok(r)
    };
    let markets = json_of(&run(cl, &["plugin", "marketplace", "list", "--json"]));
    let known = markets.as_array().and_then(|a| a.iter().find(|m| m["name"] == CLAUDE_MARKET)).cloned();
    let mut have = known.is_some();
    if let Some(path) = known
        .as_ref()
        .and_then(|k| k["path"].as_str().or(k["installLocation"].as_str()))
        .filter(|path| PathBuf::from(path).to_string_lossy().to_lowercase() != p.market.to_string_lossy().to_lowercase())
    {
        must(&["plugin", "marketplace", "remove", CLAUDE_MARKET])?;
        info(&format!("marketplace {CLAUDE_MARKET} was registered at {path}; registering it at {}", fwd(&p.market)));
        have = false;
    }
    if have {
        must(&["plugin", "marketplace", "update", CLAUDE_MARKET])?;
    } else {
        must(&["plugin", "marketplace", "add", &p.market.to_string_lossy()])?;
    }
    info(&format!("marketplace {CLAUDE_MARKET} {}", if have { "updated" } else { "added" }));
    let listed = || -> Option<Value> {
        let all = json_of(&run(cl, &["plugin", "list", "--json"]));
        let list = all.as_array().cloned().or_else(|| all["plugins"].as_array().cloned()).unwrap_or_default();
        list.into_iter().find(|x| x.to_string().contains(CLAUDE_PLUGIN_ID))
    };
    if listed().is_some() {
        let u = run(cl, &["plugin", "update", CLAUDE_PLUGIN_ID]);
        info(&format!("claude plugin update: {}", u.last_line()));
        let _ = run(cl, &["plugin", "enable", CLAUDE_PLUGIN_ID]);
    } else {
        must(&["plugin", "install", CLAUDE_PLUGIN_ID])?;
        info(&format!("installed {CLAUDE_PLUGIN_ID}"));
    }
    // Claude's cache is keyed by version: a re-render at the same version (stdio -> HTTP) is not picked up
    // by `plugin update`. Reinstall whenever the cached copy differs from what was just rendered.
    let mut mine = listed();
    let cached = |m: &Option<Value>| m.as_ref().and_then(|x| x["installPath"].as_str()).map(PathBuf::from);
    if cached(&mine).is_some_and(|dir| tree_hash(&dir) != tree_hash(&p.rendered)) {
        must(&["plugin", "uninstall", CLAUDE_PLUGIN_ID])?;
        must(&["plugin", "install", CLAUDE_PLUGIN_ID])?;
        mine = listed();
        if cached(&mine).map(|d| tree_hash(&d)) != Some(tree_hash(&p.rendered)) {
            return Err(InstallError(format!("Claude's cached plugin still differs from {}", fwd(&p.rendered))));
        }
        info("cached copy was stale: reinstalled the plugin");
    }
    res.note("Claude Code plugin", if mine.is_some() { "ok" } else { "check" }, mine.map(|m| m.to_string()).unwrap_or_else(|| "not listed".into()));
    Ok(())
}

/// The installed server over stdio (and HTTP when the service runs), and the hook under the shells
/// the apps use.
fn self_test(p: &Places, wiki_dir: &Path, port: u16, transport: &str, hook: &str, child_env: &[(String, String)]) -> Result<(), InstallError> {
    let want = "context_log,context_read,context_search,context_start,context_upsert_page";
    let check = |label: &str, r: Result<sys::McpCheck, String>| -> Result<(), InstallError> {
        let c = r.map_err(|e| InstallError(format!("MCP over {label}: {e}")))?;
        if c.tools.join(",") != want {
            return Err(InstallError(format!("MCP over {label}: unexpected tools {}", c.tools.join(","))));
        }
        if !c.instructions.contains(&fwd(wiki_dir)) {
            return Err(InstallError(format!("MCP over {label}: the server instructions do not name the wiki folder")));
        }
        if !c.start_ok {
            return Err(InstallError(format!("MCP over {label}: context_start failed")));
        }
        info(&format!("MCP over {label} OK: {}, 5 tools, context_start OK", c.server));
        Ok(())
    };
    let stdio = with_env(child_env, || sys::mcp_stdio(&p.agent, true));
    check("stdio", stdio)?;
    if transport == "http" {
        check("HTTP service", sys::mcp_http(port))?;
    }
    let env: Vec<(&str, &str)> = child_env.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
    let mut shells: Vec<(PathBuf, Vec<String>)> = vec![];
    #[cfg(windows)]
    {
        shells.push((PathBuf::from("cmd.exe"), vec!["/d".into(), "/c".into(), hook.into()]));
        shells.push((PathBuf::from("powershell.exe"), vec!["-NoProfile".into(), "-NonInteractive".into(), "-Command".into(), hook.into()]));
        if let Some(pw) = which("pwsh") {
            shells.push((pw, vec!["-NoProfile".into(), "-NonInteractive".into(), "-Command".into(), hook.into()]));
        }
        let bash = PathBuf::from(r"C:\Program Files\Git\bin\bash.exe");
        if bash.exists() {
            shells.push((bash, vec!["-c".into(), hook.into()]));
        }
    }
    #[cfg(unix)]
    {
        for sh in ["sh", "bash", "zsh"] {
            if let Some(s) = which(sh) {
                shells.push((s, vec!["-c".into(), hook.into()]));
            }
        }
    }
    for (shell, args) in shells {
        let a: Vec<&str> = args.iter().map(String::as_str).collect();
        let r = sys::check_hook(&shell, &a, &env);
        let ctx = serde_json::from_str::<Value>(&r.stdout).ok().and_then(|v| v["hookSpecificOutput"]["additionalContext"].as_str().map(String::from)).unwrap_or_default();
        if !r.ok || !ctx.starts_with(crate::hook::RULES) {
            return Err(InstallError(format!("hook command failed under {}: exit {:?}\n{}\n{}", shell.display(), r.code, r.stdout, r.stderr)));
        }
        info(&format!("hook OK under {}", shell.file_name().unwrap_or_default().to_string_lossy()));
    }
    Ok(())
}

/// Runs `f` with these variables set for the children it starts (the sandbox's fake home).
fn with_env<T>(vars: &[(String, String)], f: impl FnOnce() -> T) -> T {
    let saved: Vec<(String, Option<String>)> = vars.iter().map(|(k, _)| (k.clone(), std::env::var(k).ok())).collect();
    for (k, v) in vars {
        // SAFETY: the installer is single-threaded here (no other threads read the environment).
        unsafe { std::env::set_var(k, v) };
    }
    let r = f();
    for (k, v) in saved {
        // SAFETY: as above.
        unsafe {
            match v {
                Some(v) => std::env::set_var(&k, v),
                None => std::env::remove_var(&k),
            }
        }
    }
    r
}

// ---------------------------------------------------------------- uninstall

fn uninstall(o: &Opts) -> Result<(), InstallError> {
    let (env, _) = environment(o.sandbox.as_deref());
    let p = Places::new(&env);
    let sandbox = o.sandbox.is_some();
    let mut state = load_state(&p);
    let created = created_list(&state);
    let codex_id = state["codexPluginId"].as_str().unwrap_or("xenolith@personal").to_string();
    let cfg = read_json(&p.config).ok().flatten();
    println!("Xenolith uninstaller");
    #[cfg(windows)]
    if let Some(pkg) = windows::packaged().filter(|_| !sandbox) {
        return Err(InstallError(format!(
            "This terminal runs inside the app package {pkg}, where Windows redirects AppData writes into that app's private storage. Run it from a normal terminal: Win+R, cmd."
        )));
    }

    step("1", "Tray app and its start at sign-in");
    if !sandbox {
        for exe in [&p.tray_exe, &p.legacy_tray_exe] {
            if exe.exists() {
                let q = run_in(exe, &["--quit", "--config", &p.tray_ini.to_string_lossy()], None, &[], Duration::from_secs(40));
                info(if q.ok { "tray stopped (its curator stopped with it)" } else { "tray --quit did not finish" });
            }
        }
        #[cfg(windows)]
        {
            let task = state["tray"]["task"].as_str().unwrap_or(windows::TRAY_TASK).to_string();
            info(if windows::delete_task(&task) { "removed the logon task" } else { "no logon task" });
            info(if windows::reg_delete(windows::RUN_KEY, windows::TRAY_RUN_VALUE) { "removed the Run key entry" } else { "no Run key entry" });
        }
        #[cfg(target_os = "macos")]
        {
            let f = p.home.join("Library").join("LaunchAgents").join(format!("{}.plist", posix::TRAY_LABEL));
            if std::fs::remove_file(&f).is_ok() {
                info("removed the login item (LaunchAgent)");
            }
        }
        #[cfg(all(unix, not(target_os = "macos")))]
        {
            let f = p.app.config_dir.parent().map(|d| d.join("autostart").join("xenolith-tray.desktop"));
            if f.is_some_and(|f| std::fs::remove_file(f).is_ok()) {
                info("removed the autostart entry");
            }
        }
        #[cfg(unix)]
        for line in posix::uninstall_services(&p) {
            info(&line);
        }
    }
    for _ in 0..10 {
        if std::fs::remove_dir_all(&p.tray_dir).is_ok() || !p.tray_dir.exists() {
            break;
        }
        std::thread::sleep(Duration::from_millis(500)); // the program stays locked for a moment after it exits
    }
    info(&format!("removed {}", fwd(&p.tray_dir)));
    let _ = std::fs::remove_dir_all(&p.legacy_ui_profile);
    if p.curator_codex_home.exists() {
        info(&format!("kept the curator's Codex sign-in in {} (delete the folder to sign it out for good)", fwd(&p.curator_codex_home)));
    }

    step("2", "Plugin and local marketplaces");
    if !sandbox {
        if let Some(cl) = which("claude") {
            let u = run(cl.as_path(), &["plugin", "uninstall", CLAUDE_PLUGIN_ID]);
            info(&format!("claude plugin uninstall: {}", if u.ok { "done".into() } else { u.last_line() }));
            let m = run(cl.as_path(), &["plugin", "marketplace", "remove", CLAUDE_MARKET]);
            info(&format!("claude plugin marketplace remove: {}", if m.ok { "done".into() } else { m.last_line() }));
        }
        if let Some(cx) = which("codex") {
            let r = run(cx.as_path(), &["plugin", "remove", &codex_id]);
            info(&format!("codex plugin remove {codex_id}: {}", if r.ok { "done".into() } else { r.last_line() }));
        }
    }
    let _ = std::fs::remove_dir_all(&p.market);
    info(&format!("removed {}", fwd(&p.market)));

    step("3", "ChatGPT personal marketplace entry");
    let mut emptied = false;
    edit_file(&p.personal_market, |text| {
        let Some(t) = text else { return Ok(None) };
        let Ok(mut m) = parse_object(t, &p.personal_market) else { return Ok(None) };
        let Some(list) = m["plugins"].as_array_mut() else { return Ok(None) };
        let before = list.len();
        list.retain(|x| x["name"] != PLUGIN);
        if list.len() == before {
            return Ok(None);
        }
        emptied = list.is_empty();
        Ok(Some(to_json(&m)))
    })?;
    if emptied && created.contains(&fwd(&p.personal_market)) {
        let _ = std::fs::remove_file(&p.personal_market);
        info(&format!("deleted {} (the installer created it)", fwd(&p.personal_market)));
    }

    step("4", "Claude desktop registration");
    let mut desktop: Vec<PathBuf> = state["claudeDesktopConfigs"].as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(PathBuf::from)).collect()).unwrap_or_default();
    desktop.extend(p.claude_desktop_configs());
    desktop.dedup();
    if !desktop.is_empty() && desktop_running(o.sandbox.as_deref()) {
        warn("Claude desktop is running and would write the xenolith entry back: quit it (its tray icon > Quit), then uninstall again to remove it there.");
        desktop.clear();
    }
    for file in desktop {
        let changed = edit_file(&file, |text| {
            let Some(t) = text else { return Ok(None) };
            let Ok(mut c) = parse_object(t, &file) else { return Ok(None) };
            let Some(servers) = c["mcpServers"].as_object_mut() else { return Ok(None) };
            if servers.remove(SERVER).is_none() {
                return Ok(None);
            }
            if servers.is_empty() {
                c.as_object_mut().unwrap().remove("mcpServers");
            }
            Ok(Some(to_json(&c)))
        })?;
        if changed {
            info(&format!("removed {SERVER} from {}", fwd(&file)));
        }
    }

    step("5", "Global instruction blocks");
    for file in [&p.codex_agents, &p.claude_md] {
        let text = read_text(file)?.map(|t| t.replace("\r\n", "\n"));
        let Some(next) = remove_block(text.as_deref()) else { continue };
        if next.is_empty() && created.contains(&fwd(file)) {
            let _ = std::fs::remove_file(file);
            info(&format!("deleted {} (the installer created it)", fwd(file)));
        } else {
            edit_file(file, |_| Ok(Some(next.clone())))?;
            info(&format!("{}: block removed", fwd(file)));
        }
    }

    if let Some(text) = read_text(&p.codex_hooks)? {
        match codex_hooks_remove(&text.replace("\r\n", "\n"), &hook_command(&p)) {
            Ok(None) => {
                let _ = std::fs::remove_file(&p.codex_hooks);
                info(&format!("deleted {} (it held only Xenolith's hooks)", fwd(&p.codex_hooks)));
            }
            Ok(Some(next)) => info(&format!("{}: {}", fwd(&p.codex_hooks), if edit_file(&p.codex_hooks, |_| Ok(Some(next)))? { "Xenolith's hooks removed" } else { "nothing of Xenolith's" })),
            Err(InstallError(e)) => warn(&e),
        }
    }

    step("6", "Tool approval: ChatGPT/Codex and Claude Code");
    let a = edit_file(&p.codex_config, |t| toml_remove_approval(t, &codex_id))?;
    info(if a { "removed the ChatGPT/Codex approval setting" } else { "nothing to remove in config.toml" });
    let b = edit_file(&p.claude_settings, claude_allow_remove)?;
    info(if b { "removed the Claude Code allow rules" } else { "no Claude Code allow rules to remove" });

    step("7", "Paste file");
    let _ = std::fs::remove_file(&p.paste);

    #[cfg(any(target_os = "linux", windows))]
    if let Err(InstallError(why)) = launcher::change(&p, &mut state, false, sandbox) {
        warn(&why)
    }
    state["uninstalledAt"] = json!(xenolith_core::text::local_iso(&xenolith_core::text::now()));
    state["created"] = json!(created.into_iter().filter(|f| Path::new(f).exists()).collect::<Vec<_>>());
    write_lf(&p.state, &to_json(&state))?;
    println!("\nUninstalled. Backups (*.bak-xenolith) were kept.");
    println!("Your wiki is untouched at: {}", cfg.as_ref().and_then(|c| c["wikiDir"].as_str()).map(String::from).unwrap_or_else(|| fwd(&p.default_wiki)));
    #[cfg(windows)]
    println!("The service stays until you run `xenolith uninstall-service` in an elevated terminal.");
    println!("Programs and config remain in {} and {} (delete them to remove them).", fwd(&p.app.data_dir), fwd(&p.app.config_dir));
    Ok(())
}

// ---------------------------------------------------------------- the Windows service (elevated)

#[cfg(windows)]
mod service {
    use super::places::{Places, fwd};
    use super::windows::*;
    use super::{InstallError, info, read_json, step, warn};
    use std::path::PathBuf;
    use std::time::Duration;

    struct Log(Option<PathBuf>);

    impl Log {
        fn say(&self, msg: &str) {
            println!("{msg}");
            if let Some(f) = &self.0 {
                use std::io::Write;
                if let Ok(mut file) = std::fs::OpenOptions::new().create(true).append(true).open(f) {
                    let _ = writeln!(file, "{msg}");
                }
            }
        }
    }

    /// Registers the Xenolith service: `xenolith-service service` serving HTTP on 127.0.0.1, starting at boot,
    /// restarted on failure (and on upgrade), as the low-privilege virtual account NT SERVICE\Xenolith
    /// with Modify on the wiki, logs and state and Read on Xenolith's settings and program folders. It also
    /// lets your account start and stop this one service (the tray's "Restart service").
    pub fn install(user_sid: Option<String>, log: Option<PathBuf>) -> Result<(), InstallError> {
        let log = Log(log);
        let r = (|| -> Result<(), InstallError> {
            if !is_elevated() {
                return Err(InstallError("This needs administrator rights: run it from a terminal opened with \"Run as administrator\".".into()));
            }
            let p = Places::new(&xenolith_core::paths::process_env());
            let cfg = read_json(&p.config)?.ok_or_else(|| InstallError(format!("run `xenolith install` in a normal terminal first (missing {})", fwd(&p.config))))?;
            if !p.service.exists() || !p.service_ini.exists() {
                return Err(InstallError(format!("run `xenolith install` in a normal terminal first (missing {} or {})", fwd(&p.service), fwd(&p.service_ini))));
            }
            let wiki_dir = PathBuf::from(cfg["wikiDir"].as_str().unwrap_or(""));
            let port = cfg["httpPort"].as_u64().and_then(|x| u16::try_from(x).ok()).unwrap_or(47850);
            log.say(&format!("Xenolith service installer: {SERVICE_NAME} as {SERVICE_ACCOUNT}, port {port}"));
            let bin = format!("\"{}\" service --config \"{}\"", p.service.display(), p.service_ini.display());
            log.say(&format!("program: {bin}"));
            match service_state() {
                Some(state) => {
                    if state != "STOPPED" {
                        let _ = sc(&["stop", SERVICE_NAME]);
                        if !wait_state("STOPPED", Duration::from_secs(20)) {
                            log.say("! the service did not report STOPPED within 20 s");
                        }
                    }
                    sc_ok(&["config", SERVICE_NAME, "binPath=", &bin, "start=", "auto", "obj=", SERVICE_ACCOUNT, "DisplayName=", "Xenolith"])?;
                    log.say(&format!("updated the existing service ({state})"));
                }
                None => {
                    sc_ok(&["create", SERVICE_NAME, "binPath=", &bin, "start=", "auto", "obj=", SERVICE_ACCOUNT, "DisplayName=", "Xenolith"])?;
                    log.say("created the service");
                }
            }
            sc_ok(&["description", SERVICE_NAME, "Shared memory (xenolith MCP server) on http://127.0.0.1 for the apps and agents on this computer."])?;
            // The service also stops with an error code when an install replaces its program: these restarts are
            // how an upgrade takes effect without admin rights.
            sc_ok(&["failure", SERVICE_NAME, "reset=", "86400", "actions=", "restart/2000/restart/5000/restart/30000"])?;
            sc_ok(&["failureflag", SERVICE_NAME, "1"])?;
            log.say("start: automatic at boot; on failure or upgrade: restart after 2 s, 5 s, 30 s");
            std::fs::create_dir_all(&p.app.log_dir).map_err(|e| InstallError(e.to_string()))?;
            std::fs::create_dir_all(&p.app.config_dir).map_err(|e| InstallError(e.to_string()))?;
            std::fs::create_dir_all(&p.app.state_dir).map_err(|e| InstallError(e.to_string()))?;
            for (target, perm) in super::service_grants(&p, &wiki_dir) {
                log.say(&format!("granted {}", grant(target, perm)?));
            }
            let state = read_json(&p.state).ok().flatten().unwrap_or_default();
            let sid = user_sid
                .clone()
                .or_else(|| state["userSid"].as_str().map(String::from))
                .or_else(user_sid_fn)
                .ok_or_else(|| InstallError("could not determine your account SID; pass --user-sid S-1-...".into()))?;
            let before = sc_ok(&["sdshow", SERVICE_NAME])?.trim().to_string();
            let after = sddl_with_start_stop(&before, &sid)?;
            if after == before {
                log.say(&format!("already granted: {sid} may start and stop {SERVICE_NAME}"));
            } else {
                sc_ok(&["sdset", SERVICE_NAME, &after])?;
                log.say(&format!("granted {sid} start/stop/query on {SERVICE_NAME} only (ACE (A;;{TRAY_SERVICE_RIGHTS};;;{sid}))"));
            }
            sc_ok(&["start", SERVICE_NAME])?;
            if !wait_state("RUNNING", Duration::from_secs(20)) {
                log.say("! the service did not report RUNNING within 20 s");
            }
            match super::sys::wait_for_health(port, |h| h["ok"] == true, Duration::from_secs(20)) {
                Some(h) if h["ok"] == true => {
                    log.say(&format!("healthy: xenolith v{}, pid {}", h["version"].as_str().unwrap_or("?"), h["pid"]));
                    Ok(())
                }
                other => {
                    let tail: Vec<String> = std::fs::read_to_string(p.app.log_dir.join("service.log")).unwrap_or_default().lines().rev().take(15).map(String::from).collect();
                    Err(InstallError(format!(
                        "The service is not healthy: {}\nLast log lines:\n{}",
                        other.map(|v| v.to_string()).unwrap_or_default(),
                        tail.into_iter().rev().collect::<Vec<_>>().join("\n")
                    )))
                }
            }
        })();
        if let Err(InstallError(m)) = &r {
            log.say(&format!("Service install failed: {m}"));
        }
        r
    }

    fn user_sid_fn() -> Option<String> {
        super::windows::user_sid()
    }

    pub fn uninstall() -> Result<(), InstallError> {
        if !is_elevated() {
            return Err(InstallError("This needs administrator rights: run it from a terminal opened with \"Run as administrator\".".into()));
        }
        let p = Places::new(&xenolith_core::paths::process_env());
        let cfg = read_json(&p.config).ok().flatten();
        step("1", "Stop and delete the service");
        match service_state() {
            Some(state) => {
                if state != "STOPPED" {
                    let _ = sc(&["stop", SERVICE_NAME]);
                    wait_state("STOPPED", Duration::from_secs(20));
                }
                let d = sc(&["delete", SERVICE_NAME]);
                info(&if d.ok { "service deleted".to_string() } else { format!("sc delete: {}", d.last_line()) });
            }
            None => info("service not installed"),
        }
        step("2", "Remove folder grants");
        let wiki = cfg.as_ref().and_then(|c| c["wikiDir"].as_str()).map(PathBuf::from);
        for target in [wiki, Some(p.app.config_dir.clone()), Some(p.app.data_dir.clone()), Some(p.app.log_dir.clone()), Some(p.app.state_dir.clone())].into_iter().flatten().filter(|t| t.exists()) {
            let r = ungrant(&target);
            if r.ok { info(&format!("removed {SERVICE_ACCOUNT} from {}", fwd(&target))) } else { warn(&format!("icacls {}: {}", fwd(&target), r.last_line())) }
        }
        println!("\nService removed. Run `xenolith install` in a normal terminal to switch the apps back to stdio.");
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn an_app_that_hangs_is_not_an_app_that_says_no() {
        let sh = |script: &str, secs| run_in(Path::new("/bin/sh"), &["-c", script], None, &[], Duration::from_secs(secs));
        let no = sh("echo bad config >&2; exit 1", 10);
        assert!(!no.ok && !unanswered(&no), "its no counts");
        let hung = sh("exec sleep 30", 1);
        assert!(!hung.ok && unanswered(&hung));
        assert!(!unanswered(&sh("true", 10)));
    }

    #[test]
    fn the_model_an_older_installer_wrote_is_not_a_choice() {
        let home = Path::new("/data/curator/codex-home");
        let write = |prev: Value| curator_config(&prev, home, |n| (n == "claude").then(|| "/bin/claude".to_string()), |k| (k == "CODEX_HOME").then(|| "/moved/codex".to_string()));
        let old = write(json!({ "curator": { "model": "gpt-6.1-sol", "reasoningEffort": "medium", "codexPath": "C:\\codex.exe", "batchMax": 3 } }));
        assert_eq!((old.get("model"), old.get("reasoningEffort")), (None, None), "the default is picked at run time");
        assert_eq!((old["codexPath"].as_str(), old["claudePath"].as_str(), old["batchMax"].as_i64()), (Some("C:/codex.exe"), Some("/bin/claude"), Some(3)), "the rest stays");
        assert_eq!(old["codexUserHome"], "/moved/codex", "a service is not told of CODEX_HOME");
        assert!(old.get("claudeConfigDir").is_none());
        // Chosen: another model or effort, or the same one written since.
        assert_eq!(write(json!({ "curator": { "model": "gpt-6.1-sol", "reasoningEffort": "high" } }))["model"], "gpt-6.1-sol");
        assert_eq!(write(json!({ "defaults": 2, "curator": { "model": "gpt-6.1-sol", "reasoningEffort": "medium" } }))["model"], "gpt-6.1-sol");
    }

    #[test]
    fn replace_and_sync() {
        let dir = std::env::temp_dir().join(format!("xenolith-inst-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("src").join("sub")).unwrap();
        std::fs::write(dir.join("src").join("a.txt"), "a").unwrap();
        std::fs::write(dir.join("src").join("sub").join("b.txt"), "b").unwrap();
        let to = dir.join("to");
        std::fs::create_dir_all(&to).unwrap();
        std::fs::write(to.join("stale.txt"), "x").unwrap();
        assert_eq!(sync_dir(&dir.join("src"), &to).unwrap(), 2);
        assert_eq!(files::walk(&to), vec!["a.txt", "sub/b.txt"]);
        let dest = dir.join("bin").join("prog");
        assert_eq!(replace_file(&dir.join("src").join("a.txt"), &dest).unwrap(), "installed");
        assert_eq!(replace_file(&dir.join("src").join("a.txt"), &dest).unwrap(), "unchanged");
        assert_eq!(replace_file(&dir.join("src").join("sub").join("b.txt"), &dest).unwrap(), "installed");
        assert_eq!(std::fs::read_to_string(&dest).unwrap(), "b");
        let _ = std::fs::remove_dir_all(dir);
    }
}
