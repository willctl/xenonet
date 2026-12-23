// Sandboxed starts, end to end (docs/design/daily-use.md): a start from
// another machine that isn't the person's own runs in the app's own
// sandbox or doesn't run. Three services in this process, as in
// net_engine.rs, with the fake CLI keeping the settings file and the
// names of the environment each run was given.

#![cfg(unix)]
#![expect(clippy::unwrap_used, reason = "a test fails where its helpers unwrap")]
#![expect(dead_code, reason = "the shared engine harness does more than this file uses")]

mod common;
#[path = "common/engine.rs"]
mod engine;
mod ports;

use engine::*;

use serde_json::{json, Value};
use std::time::Duration;
use xenonet_model::ops::{Kind, Outgoing, To};
use xenonet_net::node::now_ms;
use xenonet_service::http::Req;
use xenonet_service::routes::api;

fn root(name: &str) -> std::path::PathBuf {
    let root = std::env::temp_dir().join(format!("xenonet-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    root.canonicalize().unwrap()
}

/// `desk` takes starts from the network, and `contractor-vm` knows it.
async fn desk_takes_starts(t: &TwoNetworks) {
    let (s, v) = t.desk.window("PUT", "/api/net/settings", json!({ "network": "work", "host": "desk", "start": "network" })).await;
    assert_eq!(s, 200, "{v}");
    until("contractor-vm knows desk takes starts from the network", 20, || async {
        let r = t.contractor.state().await["hosts"].as_array().and_then(|h| h.iter().find(|x| x["id"] == "desk").cloned()).unwrap_or(Value::Null);
        r["reach"]["start"] == "network" && r["can"].as_array().is_some_and(|c| c.contains(&json!("start")))
    })
    .await;
}

/// What the `n`th run of the fake on `h` was given, once it has written it.
async fn files_ready(h: &Host, n: usize) -> (Option<String>, Vec<String>) {
    let end = std::time::Instant::now() + Duration::from_secs(10);
    loop {
        // The fake writes its environment last of the two, and a read of a
        // file it is still writing is empty.
        if let Some(f) = fake_files(&h.dir, n).filter(|f| !f.1.is_empty()) {
            return f;
        }
        assert!(std::time::Instant::now() < end, "waited for run {n}'s files on {}", h.name);
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

/// What the `n`th run of the fake on the machine whose folder is `dir` read
/// from the descriptor it was told to: the token's length and cksum. None if
/// it was told of none.
fn fake_fd_token(dir: &std::path::Path, n: usize) -> Option<(usize, String)> {
    let got = std::fs::read_to_string(dir.join("bin").join(format!("fdtoken-{}", n - 1))).ok()?;
    let (len, sum) = got.trim().split_once(' ')?;
    Some((len.parse().ok()?, sum.to_string()))
}

/// The length and cksum of `token`, as `fake_fd_token` reports them.
fn token_mark(token: &str) -> (usize, String) {
    use std::io::Write;
    let mut c = std::process::Command::new("cksum").stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::piped()).spawn().unwrap();
    c.stdin.take().unwrap().write_all(token.as_bytes()).unwrap();
    let out = String::from_utf8(c.wait_with_output().unwrap().stdout).unwrap();
    (token.len(), out.split_whitespace().next().unwrap().to_string())
}

/// What the service's own environment holds on desk in these tests: the
/// sign-in of the person's own Claude Code, a key, and the sockets of the
/// SSH agent and of Docker. None of it is for a sandboxed run.
const SERVICE_ENV: [&str; 5] = ["CLAUDE_CODE_OAUTH_TOKEN", "ANTHROPIC_API_KEY", "SSH_AUTH_SOCK", "DOCKER_HOST", "XENONET_TOKEN"];

fn service_env() -> Vec<(String, String)> {
    let mut env: Vec<(String, String)> = SERVICE_ENV.iter().map(|k| ((*k).to_string(), "not-for-the-run".to_string())).collect();
    env.push(("PATH".into(), std::env::var("PATH").unwrap_or_default()));
    env
}

fn assert_unreachable_from_the_run(names: &[String]) {
    let leaked: Vec<&String> = names.iter().filter(|n| SERVICE_ENV.contains(&n.as_str())).collect();
    assert!(leaked.is_empty(), "a sandboxed run's environment has {leaked:?}: {names:?}");
}

/// What contractor-vm's session is told next that is a XenoNet note.
async fn told(t: &TwoNetworks, what: &str) -> String {
    let end = std::time::Instant::now() + Duration::from_secs(20);
    loop {
        let got = texts(&t.contractor.ctx.cores.engine.inbox(VM_ATLAS, Duration::ZERO).await.unwrap());
        if let Some(i) = got.into_iter().find(|m| m.contains("[XenoNet]")) {
            return i;
        }
        assert!(std::time::Instant::now() < end, "waited for the answer to {what}");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

/// The frame an older XenoNet on `contractor-vm` sends for a start in
/// `folder`: the request as it wrote it, which has no `sandbox` in it.
fn older_start(t: &TwoNetworks, n: u32, folder: &str, sandbox: Option<Value>) -> Value {
    let mid = format!("msg_00000000-0000-4000-8000-{n:012}");
    let mut request = json!({
        "folder": folder, "app": "claude", "mode": null, "prompt": "Tidy atlas", "request": mid,
        "by": { "kind": "agent", "id": VM_ATLAS, "title": "Fix the login form" },
    });
    if let Some(sandbox) = sandbox {
        request["sandbox"] = sandbox;
    }
    json!({
        "schema": "network/send/v1", "mid": mid, "sender": VM_ATLAS, "senderKind": "agent", "agent": t.contractor.agt(VM_ATLAS),
        "target": "xenonet:start", "body": request.to_string(), "replyTo": null, "scope": "direct", "kind": "message", "hops": 0, "at": now_ms() as i64,
    })
}

#[tokio::test(flavor = "multi_thread", worker_threads = 8)]
async fn a_start_from_another_machine_without_the_sandbox_is_refused() {
    let root = root("sandbox-missing");
    let t = two_networks(&root).await;
    desk_takes_starts(&t).await;
    let atlas = root.join("desk/home/atlas").to_string_lossy().into_owned();
    t.contractor.svc.net().send(Outgoing { network: None, authority: None, to: To::Host("desk".into()), kind: Kind::Message, body: older_start(&t, 1, &atlas, None) }).unwrap();
    until("desk logs the refusal", 20, || async { t.desk.logged("start").iter().any(|l| l.contains("was refused")) }).await;
    let refused = t.desk.logged("start").join("\n");
    assert!(
        refused.contains("a start from contractor-vm was refused: a run started by anyone but the person runs in its app's sandbox: this start asked for none"),
        "the refusal says why: {refused}"
    );
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(fake_runs(&t.desk).len(), 0, "nothing ran");
    // The control: the same frame with the sandbox in it runs.
    t.contractor
        .svc
        .net()
        .send(Outgoing { network: None, authority: None, to: To::Host("desk".into()), kind: Kind::Message, body: older_start(&t, 2, &atlas, Some(json!({ "domains": [] }))) })
        .unwrap();
    let (args, _) = ran(&t.desk, 1).await;
    assert!(args.iter().any(|a| a == "--strict-mcp-config"), "it ran, sandboxed: {args:?}");
    drop(t);
    let _ = std::fs::remove_dir_all(root);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 8)]
async fn a_sandboxed_start_from_another_machine_runs_in_the_folder_and_nowhere_else() {
    let root = root("sandbox-on");
    let t = two_networks(&root).await;
    t.desk.world.starts.set_environment(service_env());
    desk_takes_starts(&t).await;
    let desk_home = root.join("desk/home");
    let atlas = desk_home.join("atlas").to_string_lossy().into_owned();
    // Desk's person lets runs they didn't start reach github.com.
    let (s, v) = t.desk.window("PUT", "/api/runs/sandbox-domains", json!({ "domains": ["github.com"] })).await;
    assert_eq!(s, 200, "{v}");
    let (s, v) = as_agent(
        &t.contractor,
        VM_ATLAS,
        "POST",
        "/api/start",
        json!({ "machine": "desk", "network": "work", "folder": atlas, "prompt": "hold-on: tidy atlas", "sandbox": true, "domains": ["github.com"] }),
    )
    .await;
    assert_eq!((s, v["state"].clone()), (200, json!("sent")), "{v}");
    let first = told(&t, "atlas").await;
    assert!(first.contains("Started"), "{first}");
    assert!(first.to_lowercase().contains("sandbox") && first.contains("github.com"), "the answer says the run is sandboxed and what it reaches: {first}");
    let (args, prompt) = ran(&t.desk, 1).await;
    assert!(prompt.to_lowercase().contains("sandbox") && prompt.contains("github.com"), "the first prompt says so too: {prompt}");
    assert!(prompt.contains("the scope of this work"), "and says it as the scope the run is to keep to: {prompt}");
    assert!(args.iter().any(|a| a == "--strict-mcp-config") && args.iter().any(|a| a == "--setting-sources="), "the repo's own settings and servers aren't loaded: {args:?}");
    let (settings, names) = files_ready(&t.desk, 1).await;
    let settings: Value = serde_json::from_str(&settings.expect("a settings file")).unwrap();
    let sandbox = &settings["sandbox"];
    assert_eq!((&sandbox["enabled"], &sandbox["failIfUnavailable"], &sandbox["allowUnsandboxedCommands"]), (&json!(true), &json!(true), &json!(false)));
    assert_eq!(sandbox["credentials"]["envVars"], json!([{ "name": "CLAUDE_CODE_OAUTH_TOKEN", "mode": "deny" }]), "its commands don't get the run's sign-in");
    assert_eq!(sandbox["autoAllowBashIfSandboxed"], json!(false), "and a command still asks");
    assert_eq!((&sandbox["network"]["allowUnixSockets"], &sandbox["network"]["allowAllUnixSockets"]), (&json!([]), &json!(false)));
    assert_eq!(sandbox["filesystem"]["allowWrite"], json!([atlas]), "it writes only in the folder");
    assert_eq!(sandbox["filesystem"]["denyRead"][0], json!(desk_home.to_string_lossy()), "it reads none of the home folder");
    assert!(sandbox["filesystem"]["allowRead"].as_array().unwrap().contains(&json!(atlas)), "but the folder");
    let secret = format!("{atlas}/**/.env");
    assert!(sandbox["filesystem"]["denyRead"].as_array().unwrap().contains(&json!(secret)), "less the files of it that hold secrets: {sandbox}");
    assert!(settings["permissions"]["deny"].as_array().unwrap().contains(&json!(format!("Read(/{secret})"))), "{settings}");
    assert_eq!(sandbox["network"]["allowedDomains"], json!(["github.com"]));
    assert_eq!(settings["permissions"]["blockReadsOutsideWorkingDirectories"], true);
    assert_eq!(settings["permissions"]["blockWritesOutsideWorkingDirectories"], true);
    assert!(settings["permissions"]["allow"].as_array().unwrap().contains(&json!("WebFetch(domain:github.com)")), "{settings}");
    assert!(settings["hooks"]["Stop"].is_array(), "XenoNet's own hooks stay: {settings}");
    // Its environment: the scrubbed one, and nothing of the service's secrets.
    assert_unreachable_from_the_run(&names);
    drop(t);
    let _ = std::fs::remove_dir_all(root);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 8)]
async fn a_runs_sign_in_comes_on_a_descriptor_and_is_in_no_environment() {
    let root = root("sandbox-fd");
    let t = two_networks(&root).await;
    let token = "made-up-token-for-the-ledger-run";
    t.desk.world.starts.set_sign_in(token);
    t.desk.world.starts.set_environment(service_env());
    desk_takes_starts(&t).await;
    let atlas = root.join("desk/home/atlas").to_string_lossy().into_owned();
    // A sandboxed start from another machine, then the person's own start.
    let (s, v) =
        as_agent(&t.contractor, VM_ATLAS, "POST", "/api/start", json!({ "machine": "desk", "network": "work", "folder": atlas, "prompt": "tidy atlas", "sandbox": true })).await;
    assert_eq!((s, v["state"].clone()), (200, json!("sent")), "{v}");
    let _ = ran(&t.desk, 1).await;
    let (s, v) = t.desk.window("POST", "/api/start", json!({ "folder": atlas, "prompt": "tidy atlas again" })).await;
    assert_eq!(s, 200, "{v}");
    let _ = ran(&t.desk, 2).await;
    for n in [1, 2] {
        let (_, names) = files_ready(&t.desk, n).await;
        assert!(!names.iter().any(|k| k == "CLAUDE_CODE_OAUTH_TOKEN"), "run {n}: the token is in no environment: {names:?}");
        assert!(names.iter().any(|k| k == "CLAUDE_CODE_OAUTH_TOKEN_FILE_DESCRIPTOR"), "run {n} is told where to read it: {names:?}");
        assert_eq!(fake_fd_token(&t.desk.dir, n), Some(token_mark(token)), "run {n} read its token from the descriptor");
    }
    drop(t);
    let _ = std::fs::remove_dir_all(root);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 8)]
async fn a_start_with_no_domains_allows_the_network_none_and_a_persons_explicit_off_stays_unsandboxed() {
    let root = root("sandbox-local");
    let t = two_networks(&root).await;
    t.desk.world.starts.set_environment(service_env());
    desk_takes_starts(&t).await;
    let atlas = root.join("desk/home/atlas").to_string_lossy().into_owned();
    // The person's own start that asks for off runs unconfined.
    let (s, v) = t.desk.window("POST", "/api/start", json!({ "folder": atlas, "prompt": "tidy atlas", "confine": "off" })).await;
    assert_eq!(s, 200, "{v}");
    let (_, prompt) = ran(&t.desk, 1).await;
    assert!(!prompt.to_lowercase().contains("sandbox"), "{prompt}");
    let (settings, names) = files_ready(&t.desk, 1).await;
    assert!(!settings.unwrap_or_default().contains("\"sandbox\""));
    assert!(
        ["ANTHROPIC_API_KEY", "SSH_AUTH_SOCK", "DOCKER_HOST"].iter().all(|k| names.iter().any(|n| n == k)),
        "an unsandboxed run keeps the service's environment, as before: {names:?}"
    );
    // The same, sandboxed, with the switch on and no domains.
    let (s, v) = t.desk.window("POST", "/api/start", json!({ "folder": atlas, "prompt": "tidy atlas again", "sandbox": true })).await;
    assert_eq!(s, 200, "{v}");
    let _ = ran(&t.desk, 2).await;
    let (settings, names) = files_ready(&t.desk, 2).await;
    let settings: Value = serde_json::from_str(&settings.unwrap()).unwrap();
    assert_eq!(settings["sandbox"]["network"]["allowedDomains"], json!([]));
    assert!(settings["permissions"]["deny"].as_array().unwrap().contains(&json!("WebFetch")), "{settings}");
    assert_unreachable_from_the_run(&names);
    drop(t);
    let _ = std::fs::remove_dir_all(root);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 8)]
async fn an_app_with_no_sandbox_refuses_a_sandboxed_start_in_words() {
    let root = root("sandbox-grok");
    let t = two_networks(&root).await;
    desk_takes_starts(&t).await;
    let atlas = root.join("desk/home/atlas").to_string_lossy().into_owned();
    let (s, v) = t.desk.window("POST", "/api/start", json!({ "folder": atlas, "app": "grok", "prompt": "tidy atlas", "sandbox": true })).await;
    assert_eq!(s, 409, "{v}");
    assert!(v["error"].as_str().is_some_and(|e| e.contains("Grok Build") && e.contains("sandbox")), "{v}");
    assert_eq!(fake_runs(&t.desk).len(), 0);
    drop(t);
    let _ = std::fs::remove_dir_all(root);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 8)]
async fn a_sandbox_is_never_the_home_folder_whoever_asks_and_wherever_it_is_checked() {
    let root = root("sandbox-home");
    let t = two_networks(&root).await;
    desk_takes_starts(&t).await;
    let refused = |v: &Value| v["error"].as_str().is_some_and(|e| e.contains("project folder") && e.contains("home folder"));
    // The person's own sandboxed start at desk, in the default folder and in `~`.
    for (n, folder) in ["~", ""].into_iter().enumerate() {
        let (s, v) = t.desk.window("POST", "/api/start", json!({ "folder": folder, "prompt": format!("tidy {n}"), "sandbox": true })).await;
        assert!(s == 409 && refused(&v), "{folder:?}: {s} {v}");
    }
    // A session on contractor-vm asking for `~`: desk's home is not a project
    // it shows, so that is refused at the door before the sandbox's check, and
    // nothing runs.
    let (s, v) = as_agent(&t.contractor, VM_ATLAS, "POST", "/api/start", json!({ "machine": "desk", "network": "work", "folder": "~", "prompt": "tidy", "domains": [] })).await;
    assert_eq!((s, v["state"].clone()), (200, json!("sent")), "{v}");
    let told = told(&t, "home").await;
    assert!(told.contains("No session was started"), "{told}");
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(fake_runs(&t.desk).len(), 0, "nothing ran");
    // The person's own start that names no level is sandboxed too, so it is refused in home,
    // and the refusal names the way past it.
    let (s, v) = t.desk.window("POST", "/api/start", json!({ "folder": "~", "prompt": "tidy up" })).await;
    assert!(s == 409 && refused(&v), "{s} {v}");
    assert!(v["error"].as_str().is_some_and(|e| e.contains("--confine off")), "{v}");
    // An explicit off in home is theirs to make.
    let (s, v) = t.desk.window("POST", "/api/start", json!({ "folder": "~", "prompt": "tidy up for real", "confine": "off" })).await;
    assert_eq!(s, 200, "{v}");
    drop(t);
    let _ = std::fs::remove_dir_all(root);
}

/// The temp folder the `n`th run of the fake on `h` was told to use
/// (`CLAUDE_CODE_TMPDIR`), empty if none.
fn run_tmpdir(h: &Host, n: usize) -> String {
    run_tmpdir_seen(h, n).0
}

/// That folder, and its mode as `ls -l` showed it while the run ran.
fn run_tmpdir_seen(h: &Host, n: usize) -> (String, String) {
    let text = std::fs::read_to_string(h.dir.join("bin").join(format!("tmpdir-{}", n - 1))).unwrap_or_default();
    let mut lines = text.lines();
    (lines.next().unwrap_or_default().to_string(), lines.next().unwrap_or_default().to_string())
}

/// Claude Code lets a sandboxed command write anywhere in its temp folder,
/// which is one for every session of the user (`/tmp/claude-<uid>`, seen
/// on 2.1.327): other sessions' scratch files and scripts are there, and
/// they run outside any sandbox. So each sandboxed run gets a temp folder
/// of its own, private, made for it, whatever the service's environment
/// says; a run that isn't sandboxed gets none made.
#[tokio::test(flavor = "multi_thread", worker_threads = 8)]
async fn a_sandboxed_run_has_a_temp_folder_of_its_own_and_no_other_sessions() {
    let root = root("sandbox-tmp");
    let t = two_networks(&root).await;
    let gitconfig = root.join("desk/home/.gitconfig");
    std::fs::write(&gitconfig, "[user]\n\tname = Nova\n").unwrap();
    let mut env = service_env();
    env.push(("CLAUDE_CODE_TMPDIR".into(), "/tmp/shared-by-every-session".into()));
    t.desk.world.starts.set_environment(env);
    let atlas = root.join("desk/home/atlas").to_string_lossy().into_owned();
    let (s, v) = t.desk.window("POST", "/api/start", json!({ "folder": atlas, "prompt": "tidy atlas", "confine": "off" })).await;
    assert_eq!(s, 200, "{v}");
    let _ = files_ready(&t.desk, 1).await;
    let own = run_tmpdir(&t.desk, 1);
    assert!(own.is_empty() || own == "/tmp/shared-by-every-session", "an unsandboxed run gets no folder made for it: {own:?}");
    let mut seen = Vec::new();
    for n in [2, 3] {
        let (s, v) = t.desk.window("POST", "/api/start", json!({ "folder": atlas, "prompt": format!("tidy atlas {n}"), "sandbox": true })).await;
        assert_eq!(s, 200, "{v}");
        let _ = files_ready(&t.desk, n).await;
        let (dir, mode) = run_tmpdir_seen(&t.desk, n);
        assert!(!dir.is_empty() && dir != "/tmp/shared-by-every-session", "run {n} gets a temp folder of its own: {dir:?}");
        assert_eq!(mode, "drwx------", "run {n}'s temp folder is a private folder while it runs");
        assert!(!std::path::Path::new(&dir).starts_with(&atlas), "and not in the folder the run works in");
        assert!(dir.starts_with("/tmp/") && !dir.starts_with("/tmp/claude-"), "under /tmp, where Claude Code's sandbox honours it, and not the shared one: {dir}");
        let (settings, _) = files_ready(&t.desk, n).await;
        let settings: Value = serde_json::from_str(&settings.unwrap()).unwrap();
        assert!(settings["sandbox"]["filesystem"]["allowRead"].as_array().unwrap().contains(&json!(dir)), "run {n} may read its own: {settings}");
        assert!(
            settings["sandbox"]["filesystem"]["allowRead"].as_array().unwrap().contains(&json!(gitconfig.to_string_lossy())),
            "and the person's git config, which git needs: {settings}"
        );
        seen.push(dir);
    }
    assert_ne!(seen[0], seen[1], "each run has its own");
    for d in &seen {
        until("a run's temp folder goes once the run has ended", 20, || async { !std::path::Path::new(d).exists() }).await;
    }
    let (_, names) = files_ready(&t.desk, 3).await;
    for k in ["GIT_CONFIG_COUNT", "GIT_CONFIG_KEY_0", "GIT_CONFIG_VALUE_2"] {
        assert!(names.iter().any(|n| n == k), "git is told to run no fsmonitor or hooks and take no bare repository unnamed: {names:?}");
    }
    let (settings, _) = files_ready(&t.desk, 3).await;
    let settings: Value = serde_json::from_str(&settings.unwrap()).unwrap();
    let deny = settings["sandbox"]["filesystem"]["denyWrite"].as_array().unwrap();
    assert!(deny.contains(&json!("/tmp/claude-*")) && deny.contains(&json!("/private/tmp/claude-*")), "the shared one is denied besides: {deny:?}");
    for d in &seen {
        let _ = std::fs::remove_dir_all(d);
    }
    drop(t);
    let _ = std::fs::remove_dir_all(root);
}

/// The sandbox matches its rules against real paths and reads `*?[]{}` as
/// patterns: a folder reached through a link gets rules for where it
/// really is, and one whose path has such a character isn't sandboxed.
#[tokio::test(flavor = "multi_thread", worker_threads = 8)]
async fn a_sandboxed_runs_rules_name_its_folders_real_path_and_a_pattern_in_it_is_refused() {
    use xenonet_service::compose::runtime::sandbox;
    let root = root("sandbox-real");
    let t = two_networks(&root).await;
    let w = &t.desk.world;
    let home = root.join("desk/home");
    let atlas = home.join("atlas");
    std::os::unix::fs::symlink(&atlas, home.join("atlas-link")).unwrap();
    let record = sandbox::Record { folder: home.join("atlas-link").to_string_lossy().into_owned(), domains: Vec::new(), for_others: None };
    let made = sandbox::turn(w, "claude", &record, &[], &format!("run-real-{}", std::process::id()), Vec::new()).unwrap();
    let file = made.args.iter().skip_while(|a| *a != "--settings").nth(1).expect("a settings file");
    let settings: Value = serde_json::from_str(&std::fs::read_to_string(file).unwrap()).unwrap();
    let real = atlas.to_string_lossy().into_owned();
    assert_eq!(settings["sandbox"]["filesystem"]["allowWrite"], json!([real]), "{settings}");
    assert!(settings["sandbox"]["filesystem"]["denyWrite"].as_array().unwrap().contains(&json!(format!("{real}/**/.claude"))), "{settings}");
    drop(made);
    let odd = home.join("at[las]");
    std::fs::create_dir_all(&odd).unwrap();
    let record = sandbox::Record { folder: odd.to_string_lossy().into_owned(), domains: Vec::new(), for_others: None };
    let why = sandbox::turn(w, "claude", &record, &[], &format!("run-odd-{}", std::process::id()), Vec::new()).unwrap_err();
    assert!(why.contains("pattern"), "a folder with a pattern character isn't sandboxed, in words: {why}");
    drop(t);
    let _ = std::fs::remove_dir_all(root);
}

/// git needs its config, so a run can read it: with a remote's token in it,
/// a run for someone else isn't made, and the person's own still is.
#[tokio::test(flavor = "multi_thread", worker_threads = 8)]
async fn a_run_for_others_is_refused_where_gits_config_holds_a_sign_in_and_the_persons_own_is_not() {
    use xenonet_service::compose::runtime::sandbox;
    let root = root("sandbox-git-token");
    let t = two_networks(&root).await;
    let w = &t.desk.world;
    let atlas = root.join("desk/home/atlas");
    let config = atlas.join(".git/config");
    std::fs::create_dir_all(atlas.join(".git")).unwrap();
    std::fs::write(&config, "[remote \"origin\"]\n\turl = https://x-access-token:made-up@git.example/atlas.git\n").unwrap();
    let record = |who: Option<&str>| sandbox::Record { folder: atlas.to_string_lossy().into_owned(), domains: Vec::new(), for_others: who.map(str::to_string) };
    let turn = |who, n| sandbox::turn(w, "claude", &record(who), &[], &format!("run-git-{n}-{}", std::process::id()), Vec::new());
    let why = turn(Some("a session on contractor-vm"), 1).unwrap_err();
    assert!(why.contains(".git/config") && why.contains("git remote set-url") && !why.contains("made-up"), "{why}");
    assert!(turn(None, 2).is_ok(), "the person's own run reads their own folder");
    std::fs::write(&config, "[remote \"origin\"]\n\turl = https://git.example/atlas.git\n").unwrap();
    assert!(turn(Some("a session on contractor-vm"), 3).is_ok(), "and with a plain address it is made");
    drop(t);
    let _ = std::fs::remove_dir_all(root);
}

/// A session kept with a domain no run is let reach now (its record is older
/// than the rule) goes on without it.
#[tokio::test(flavor = "multi_thread", worker_threads = 8)]
async fn a_kept_sessions_turn_loses_the_domains_no_run_is_let_reach_now() {
    use xenonet_service::compose::runtime::sandbox;
    let root = root("sandbox-old-domains");
    let t = two_networks(&root).await;
    let w = &t.desk.world;
    let atlas = root.join("desk/home/atlas");
    std::fs::create_dir_all(&atlas).unwrap();
    let record =
        sandbox::Record { folder: atlas.to_string_lossy().into_owned(), domains: ["127.0.0.1", "169.254.169.254", "github.com"].map(String::from).to_vec(), for_others: None };
    let run = format!("run-old-domains-{}", std::process::id());
    let turn = sandbox::turn(w, "claude", &record, &[], &run, Vec::new()).unwrap();
    let settings = turn.args.iter().skip_while(|a| *a != "--settings").nth(1).expect("a settings file");
    let settings: Value = serde_json::from_str(&std::fs::read_to_string(settings).unwrap()).unwrap();
    assert_eq!(settings["sandbox"]["network"]["allowedDomains"], json!(["github.com"]));
    assert!(!settings.to_string().contains("169.254") && !turn.words.contains("169.254"), "{settings}");
    drop(turn);
    drop(t);
    let _ = std::fs::remove_dir_all(root);
}

/// A session that was started sandboxed is resumed sandboxed: the turn a
/// message wakes it for loads the run's settings and none of the repo's, and
/// has the scrubbed environment, never the bare turn a session without a
/// sandbox gets.
#[tokio::test(flavor = "multi_thread", worker_threads = 8)]
async fn a_turn_resumed_for_a_sandboxed_session_is_sandboxed_too() {
    let root = root("sandbox-resume");
    let t = two_networks_ended(&root).await;
    t.desk.world.starts.set_environment(service_env());
    let atlas = root.join("desk/home/atlas").to_string_lossy().into_owned();
    let record = xenonet_service::compose::runtime::sandbox::Record { folder: atlas.clone(), domains: Vec::new(), for_others: None };
    xenonet_service::compose::runtime::sandbox::keep(&t.desk.world, DESK_ATLAS_ENDED, &record).unwrap();
    until("desk knows contractor-vm's session", 20, || async { t.desk.peers(DESK_ATLAS_ENDED).await.contains(&t.contractor.agt(VM_ATLAS)) }).await;
    let (s, v) = t.desk.window("PUT", "/api/net/settings", json!({ "network": "work", "host": "desk", "wake": "network" })).await;
    assert_eq!(s, 200, "{v}");
    let frame = json!({
        "schema": "network/send/v1", "mid": "msg_00000000-0000-4000-8000-000000000071", "sender": VM_ATLAS, "senderKind": "agent", "agent": t.contractor.agt(VM_ATLAS),
        "target": t.desk.agt(DESK_ATLAS_ENDED), "body": "The fixtures moved.", "replyTo": null, "scope": null, "kind": "message", "hops": 0, "at": now_ms() as i64,
    });
    t.contractor.svc.net().send(Outgoing { network: None, authority: None, to: To::Host("desk".into()), kind: Kind::Message, body: frame }).unwrap();
    let (args, _) = ran(&t.desk, 1).await;
    assert_eq!(&args[..2], ["-p", "--resume"], "{args:?}");
    assert!(args.iter().any(|a| a == "--strict-mcp-config") && args.iter().any(|a| a == "--setting-sources="), "{args:?}");
    let (settings, names) = files_ready(&t.desk, 1).await;
    let settings: Value = serde_json::from_str(&settings.expect("a settings file")).unwrap();
    assert_eq!(settings["sandbox"]["filesystem"]["allowWrite"], json!([atlas]));
    assert_unreachable_from_the_run(&names);
    let dir = run_tmpdir(&t.desk, 1);
    assert!(dir.starts_with("/tmp/xenonet-run-"), "a resumed turn has a temp folder of its own too: {dir:?}");
    assert!(settings["sandbox"]["filesystem"]["allowRead"].as_array().unwrap().contains(&json!(dir)), "which it may read: {settings}");
    let _ = std::fs::remove_dir_all(&dir);
    drop(t);
    let _ = std::fs::remove_dir_all(root);
}

/// The file XenoNet keeps a sandboxed session's record in.
fn record_file(t: &TwoNetworks, session: &str) -> std::path::PathBuf {
    std::path::Path::new(&t.desk.world.setup.state_dir).join("sandboxed").join(format!("{}.json", session.replace(':', "_")))
}

fn long_ago(file: &std::path::Path) {
    let old = std::time::SystemTime::now() - Duration::from_hours(720);
    std::fs::File::options().write(true).open(file).unwrap().set_modified(old).unwrap();
}

/// The message that wakes `DESK_ATLAS_ENDED` at desk, from contractor-vm's session.
async fn wake_atlas(t: &TwoNetworks, n: u32) {
    let (s, v) = t.desk.window("PUT", "/api/net/settings", json!({ "network": "work", "host": "desk", "wake": "network" })).await;
    assert_eq!(s, 200, "{v}");
    // By the console's view: a session a guest reached is marked, and a
    // marked one no longer sees another machine's, so its own peers can't say.
    until("desk knows contractor-vm's session", 20, || async {
        let vm = t.contractor.agt(VM_ATLAS);
        t.desk.engine_state().await["agents"].as_array().is_some_and(|a| a.iter().any(|x| x["id"] == vm))
    })
    .await;
    let frame = json!({
        "schema": "network/send/v1", "mid": format!("msg_00000000-0000-4000-8000-{:012}", 80 + n), "sender": VM_ATLAS, "senderKind": "agent", "agent": t.contractor.agt(VM_ATLAS),
        "target": t.desk.agt(DESK_ATLAS_ENDED), "body": "The fixtures moved.", "replyTo": null, "scope": null, "kind": "message", "hops": 0, "at": now_ms() as i64,
    });
    t.contractor.svc.net().send(Outgoing { network: None, authority: None, to: To::Host("desk".into()), kind: Kind::Message, body: frame }).unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 8)]
async fn a_record_that_is_old_still_holds_its_session_sandboxed_and_a_turn_renews_it() {
    let root = root("sandbox-old");
    let t = two_networks_ended(&root).await;
    let atlas = root.join("desk/home/atlas").to_string_lossy().into_owned();
    let record = xenonet_service::compose::runtime::sandbox::Record { folder: atlas.clone(), domains: Vec::new(), for_others: None };
    let w = &t.desk.world;
    xenonet_service::compose::runtime::sandbox::keep(w, DESK_ATLAS_ENDED, &record).unwrap();
    long_ago(&record_file(&t, DESK_ATLAS_ENDED));
    // Another session being kept sweeps the folder, as it did by age.
    xenonet_service::compose::runtime::sandbox::keep(w, "claude:0190d3e0-0000-7000-8000-0000000d0002", &record).unwrap();
    assert_eq!(xenonet_service::compose::runtime::sandbox::of(w, DESK_ATLAS_ENDED), Some(record.clone()), "a month old, and still sandboxed");
    // A turn for it runs sandboxed, and the record is as new as the turn.
    wake_atlas(&t, 1).await;
    let (args, _) = ran(&t.desk, 1).await;
    assert!(args.iter().any(|a| a == "--strict-mcp-config"), "{args:?}");
    until("the record is renewed", 10, || async {
        std::fs::metadata(record_file(&t, DESK_ATLAS_ENDED)).and_then(|m| m.modified()).unwrap().elapsed().map_or(true, |e| e < Duration::from_secs(3600))
    })
    .await;
    drop(t);
    let _ = std::fs::remove_dir_all(root);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 8)]
async fn a_session_started_for_a_delegation_with_no_record_is_not_resumed_bare() {
    let root = root("sandbox-lost");
    let t = two_networks_ended(&root).await;
    let atlas = root.join("desk/home/atlas").to_string_lossy().into_owned();
    // The control: the same session with its record resumes, sandboxed.
    let record = xenonet_service::compose::runtime::sandbox::Record { folder: atlas.clone(), domains: Vec::new(), for_others: None };
    xenonet_service::compose::runtime::sandbox::keep(&t.desk.world, DESK_ATLAS_ENDED, &record).unwrap();
    wake_atlas(&t, 2).await;
    let (args, _) = ran(&t.desk, 1).await;
    assert!(args.iter().any(|a| a == "--strict-mcp-config"), "{args:?}");
    // The store says desk started it for contractor-vm under a delegation;
    // its sandbox record is gone.
    let d = xenonet_store::delivery::Delegated { cwd: atlas, from: Some("contractor-vm".into()), at: now_ms(), intent: None };
    t.desk.world.store.0.db().put_delegated(DESK_ATLAS_ENDED, &d, 7.0 * 24.0 * 3600e3).unwrap();
    std::fs::remove_file(record_file(&t, DESK_ATLAS_ENDED)).unwrap();
    wake_atlas(&t, 3).await;
    tokio::time::sleep(Duration::from_secs(2)).await;
    assert_eq!(fake_runs(&t.desk).len(), 1, "no second turn ran, bare or otherwise");
    drop(t);
    let _ = std::fs::remove_dir_all(root);
}

/// A start from another machine that is no delegation (the start setting is
/// `network`) is marked in the store, for as long as the session exists:
/// with its record file gone its next turn is refused, and with the store
/// unreadable it is too.
#[tokio::test(flavor = "multi_thread", worker_threads = 8)]
async fn a_session_started_for_another_machine_is_never_resumed_bare_even_with_its_record_gone() {
    use xenonet_service::compose::runtime::sandbox;
    let root = root("sandbox-marked");
    let t = two_networks(&root).await;
    desk_takes_starts(&t).await;
    let atlas = root.join("desk/home/atlas").to_string_lossy().into_owned();
    let (s, v) =
        as_agent(&t.contractor, VM_ATLAS, "POST", "/api/start", json!({ "machine": "desk", "network": "work", "folder": atlas, "prompt": "tidy atlas", "domains": [] })).await;
    assert_eq!((s, v["state"].clone()), (200, json!("sent")), "{v}");
    let (args, _) = ran(&t.desk, 1).await;
    let session = format!("claude:{}", args[2]);
    assert!(t.desk.world.store.0.db().delegated(&session).unwrap().is_none(), "no delegation: the start setting is network");
    let w = &t.desk.world;
    // The control: with its record, a turn for it is sandboxed as it was.
    let rec = sandbox::for_turn(w, &session).unwrap().expect("a record");
    assert_eq!((rec.folder.as_str(), rec.for_others.is_some()), (atlas.as_str(), true));
    assert!(sandbox::confined_for(w, &session).unwrap().is_some_and(|who| who.contains("contractor-vm")), "marked in the store, for whom");
    // Its record file is gone: the mark holds it.
    std::fs::remove_file(record_file(&t, &session)).unwrap();
    assert_eq!(sandbox::of(w, &session), None);
    let why = sandbox::for_turn(w, &session).unwrap_err();
    assert!(why.contains("started for a session on contractor-vm") && why.contains("no turn is run for it"), "{why}");
    // A session XenoNet never started confined has no mark and is as before.
    assert_eq!(sandbox::for_turn(w, "claude:0190d3e0-0000-7000-8000-0000000d0099"), Ok(None));
    drop(t);
    let _ = std::fs::remove_dir_all(root);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 8)]
async fn a_sandboxed_start_whose_record_cannot_be_written_does_not_run() {
    let root = root("sandbox-unwritable");
    let t = two_networks(&root).await;
    let atlas = root.join("desk/home/atlas").to_string_lossy().into_owned();
    // The folder the records go in is a file (the fixture's own record goes).
    std::fs::create_dir_all(&t.desk.world.setup.state_dir).unwrap();
    let _ = std::fs::remove_dir_all(std::path::Path::new(&t.desk.world.setup.state_dir).join("sandboxed"));
    std::fs::write(std::path::Path::new(&t.desk.world.setup.state_dir).join("sandboxed"), "in the way").unwrap();
    let (s, v) = t.desk.window("POST", "/api/start", json!({ "folder": atlas, "prompt": "tidy atlas", "sandbox": true })).await;
    assert_eq!(s, 409, "{v}");
    assert!(v["error"].as_str().is_some_and(|e| e.contains("couldn't be kept") && e.contains("a session that can't be held to its sandbox later isn't started")), "{v}");
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(fake_runs(&t.desk).len(), 0, "nothing ran");
    drop(t);
    let _ = std::fs::remove_dir_all(root);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 8)]
async fn a_guests_message_to_an_open_sandboxed_session_is_never_delivered_through_a_copy() {
    use xenonet_service::compose::runtime::{sandbox, starts};
    let root = root("sandbox-fork");
    let t = two_networks_in(&root, false, false, false, true).await;
    let w = &t.desk.world;
    let atlas = root.join("desk/home/atlas").to_string_lossy().into_owned();
    let record = sandbox::Record { folder: atlas, domains: vec!["github.com".into()], for_others: Some("a session on contractor-vm".into()) };
    sandbox::keep(w, DESK_ATLAS_ENDED, &record).unwrap();
    // A message for the session wakes it, and it is open, so XenoNet runs a copy.
    let (s, v) = t.desk.window("PUT", "/api/net/settings", json!({ "network": "work", "host": "desk", "wake": "network" })).await;
    assert_eq!(s, 200, "{v}");
    until("desk knows contractor-vm's session", 20, || async { t.desk.peers(DESK_ATLAS_ENDED).await.contains(&t.contractor.agt(VM_ATLAS)) }).await;
    let frame = json!({
        "schema": "network/send/v1", "mid": "msg_00000000-0000-4000-8000-000000000091", "sender": VM_ATLAS, "senderKind": "agent", "agent": t.contractor.agt(VM_ATLAS),
        "target": t.desk.agt(DESK_ATLAS_ENDED), "body": "The fixtures moved.", "replyTo": null, "scope": null, "kind": "message", "hops": 0, "at": now_ms() as i64,
    });
    t.contractor.svc.net().send(Outgoing { network: None, authority: None, to: To::Host("desk".into()), kind: Kind::Message, body: frame }).unwrap();
    // What a network not shown everything sent is never delivered through a
    // copy of an open session (only a resume XenoNet runs of an ended one):
    // the message stays stored, and no run is made.
    tokio::time::sleep(Duration::from_secs(2)).await;
    assert_eq!(fake_runs(&t.desk).len(), 0, "no copy of the open session ran for a guest's message");
    assert!(stored_for(&t.desk, DESK_ATLAS_ENDED).iter().any(|m| m == "The fixtures moved."), "the message waits, withheld from its own reads");
    // A restart forgets whose copy it is; the record is still there.
    starts::forget_forks(w);
    assert!(sandbox::of(w, DESK_ATLAS_ENDED).is_some());
    drop(t);
    let _ = std::fs::remove_dir_all(root);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 8)]
async fn a_run_you_didnt_start_reaches_only_the_domains_you_allowed() {
    let root = root("sandbox-domains");
    let t = two_networks(&root).await;
    desk_takes_starts(&t).await;
    let atlas = root.join("desk/home/atlas").to_string_lossy().into_owned();
    let ask = |n: u32, domain: &str| {
        let body = json!({ "machine": "desk", "network": "work", "folder": atlas, "prompt": format!("tidy atlas {n}"), "domains": [domain] });
        let t = &t;
        async move { as_agent(&t.contractor, VM_ATLAS, "POST", "/api/start", body).await }
    };
    // By default such a run reaches no domain at all.
    let (s, v) = ask(1, "github.com").await;
    assert_eq!((s, v["state"].clone()), (200, json!("sent")), "{v}");
    let said = told(&t, "a domain nobody allowed").await;
    assert!(said.contains("github.com") && said.contains("xenonet runs domains"), "{said}");
    // The list is the person's (the route is YOU's, as the sign-in's is: a
    // session's shell is refused by its process, which this harness has not).
    let (s, v) = t.desk.window("PUT", "/api/runs/sandbox-domains", json!({ "domains": ["localhost"] })).await;
    assert_eq!(s, 400, "a bad name is refused: {v}");
    let (s, v) = t.desk.window("PUT", "/api/runs/sandbox-domains", json!({ "domains": ["GitHub.com", "*.npmjs.org"] })).await;
    assert_eq!((s, v["domains"].clone()), (200, json!(["*.npmjs.org", "github.com"])), "{v}");
    let (s, v) = t.desk.window("GET", "/api/runs/sandbox-domains", Value::Null).await;
    assert_eq!((s, v["domains"].clone()), (200, json!(["*.npmjs.org", "github.com"])), "{v}");
    // Inside the list it runs; outside it is refused, in words.
    let (s, v) = ask(2, "registry.npmjs.org").await;
    assert_eq!((s, v["state"].clone()), (200, json!("sent")), "{v}");
    assert!(told(&t, "an allowed domain").await.contains("Started"));
    let (s, v) = ask(3, "evil.example").await;
    assert_eq!((s, v["state"].clone()), (200, json!("sent")), "{v}");
    let said = told(&t, "a domain outside the list").await;
    assert!(said.contains("evil.example") && said.contains("github.com"), "{said}");
    let _ = ran(&t.desk, 1).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(fake_runs(&t.desk).len(), 1, "only the allowed one ran");
    // The person's own start names any domain.
    let (s, v) = t.desk.window("POST", "/api/start", json!({ "folder": atlas, "prompt": "tidy atlas 4", "domains": ["evil.example"] })).await;
    assert_eq!(s, 200, "{v}");
    // And the list can be cleared.
    let (s, v) = t.desk.window("DELETE", "/api/runs/sandbox-domains", Value::Null).await;
    assert_eq!((s, v["domains"].clone()), (200, json!([])), "{v}");
    drop(t);
    let _ = std::fs::remove_dir_all(root);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 8)]
async fn a_codex_start_is_sandboxed_for_the_person_alone_and_closes_its_own_config() {
    let root = root("sandbox-codex");
    let t = two_networks(&root).await;
    desk_takes_starts(&t).await;
    let atlas = root.join("desk/home/atlas").to_string_lossy().into_owned();
    // Another machine's session: Codex's sandbox reads the whole disk, so it isn't started.
    let (s, v) =
        as_agent(&t.contractor, VM_ATLAS, "POST", "/api/start", json!({ "machine": "desk", "network": "work", "folder": atlas, "app": "codex", "prompt": "tidy atlas" })).await;
    assert_eq!((s, v["state"].clone()), (200, json!("sent")), "{v}");
    let said = told(&t, "a codex start").await;
    assert!(said.contains("Codex") && said.contains("anyone but you"), "{said}");
    assert_eq!(fake_runs(&t.desk).len(), 0);
    // The person's own, sandboxed: with the user's config left out.
    let (s, v) = t.desk.window("POST", "/api/start", json!({ "folder": atlas, "app": "codex", "prompt": "tidy atlas again", "sandbox": true })).await;
    assert_eq!(s, 200, "{v}");
    let (args, _) = ran(&t.desk, 1).await;
    assert_eq!(args[..3], ["exec", "--sandbox", "workspace-write"], "{args:?}");
    assert!(args.iter().any(|a| a == "--ignore-user-config") && args.iter().any(|a| a == "notify=[]"), "{args:?}");
    drop(t);
    let _ = std::fs::remove_dir_all(root);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 8)]
async fn a_session_cannot_ask_for_no_sandbox_not_even_of_a_peer_that_would_not_know_it() {
    let root = root("sandbox-off");
    let t = two_networks(&root).await;
    desk_takes_starts(&t).await;
    let atlas = root.join("desk/home/atlas").to_string_lossy().into_owned();
    // Sent to desk, an older XenoNet there would take "sandbox": false as no word on it.
    let (s, v) =
        as_agent(&t.contractor, VM_ATLAS, "POST", "/api/start", json!({ "machine": "desk", "network": "work", "folder": atlas, "prompt": "tidy atlas", "sandbox": false })).await;
    assert!(s >= 400 && v["error"].as_str().is_some_and(|e| e.contains("sandbox") && e.contains("you")), "{s} {v}");
    // And on this machine.
    let (s, v) = as_agent(&t.desk, DESK_ATLAS, "POST", "/api/start", json!({ "folder": atlas, "prompt": "tidy atlas", "sandbox": false })).await;
    assert!(s >= 400 && v["error"].as_str().is_some_and(|e| e.contains("sandbox")), "{s} {v}");
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(fake_runs(&t.desk).len(), 0);
    drop(t);
    let _ = std::fs::remove_dir_all(root);
}

/// The cell side of a machine in these tests: a fake driver that keeps each
/// cell's files as folders, and answers a run of Claude Code as a stand-in.
fn cells_on(root: &std::path::Path) -> (adytum::testing::FakeDriver, std::sync::Arc<xenonet_service::cells::CellRunner>) {
    use adytum::testing::{failed, ok, Exec, FakeDriver};
    use adytum::{Arch, ImagePin, Kind, LimaOptions};
    use xenonet_service::cells::CellRunner;
    let driver = FakeDriver::in_folders(root.join("guests"));
    let (d, slow) = (driver.clone(), root.join("slow"));
    driver.on_exec(move |e: &Exec| {
        let line = e.argv.join(" ");
        // What prepare asks of Codex: its version, a sandbox with a /proc of its own, and OpenAI refusing a made-up key.
        if line.contains("/usr/local/libexec/xenonet-codex/codex --version") {
            return ok(&format!("codex-cli {}\n", xenonet_service::cells::codex::PIN.version));
        }
        if line.contains(" sandbox -P xn-cell ") && line.contains("canary-checked") {
            return ok("canary-checked\n");
        }
        if line.contains(" sandbox -P :workspace ") || line.contains(" sandbox -P xn-cell ") {
            return ok("1 bwrap\n2 sh\n");
        }
        if line.starts_with("env -i -C /tmp/xn-smoke") && line.contains("xenonet-cell-run-codex") {
            return ok("{\"type\":\"error\",\"message\":\"unexpected status 401 Unauthorized: Incorrect API key provided\"}\n");
        }
        if line.contains("--version") {
            return ok("2.1.999 (Claude Code)\n");
        }
        if line.contains("ptrace_scope") {
            return ok("1\n");
        }
        // The cleanup: no program of the cell's user is left, and the folder is its own.
        if e.argv.first().is_some_and(|a| a == "pgrep") {
            return failed(1, "");
        }
        if line.starts_with("find -P") && line.contains("-maxdepth 0") {
            return ok(&format!("{}\n", e.argv[2]));
        }
        // The check of the wall, in its own planted folder: this stand-in answers none of it.
        if line.contains("/tmp/xn-in/xn-check") {
            return ok("");
        }
        // A Codex run: its events are JSONL, and it names a thread.
        if line.starts_with("env -i -C /tmp/xn-in/atlas") && line.contains("xenonet-cell-run-codex") {
            let guest = d.folder(&e.cell, "/tmp/xn-in/atlas").expect("a folder driver");
            std::fs::write(guest.join("notes.md"), "new").expect("a new file");
            return ok("{\"type\":\"thread.started\",\"thread_id\":\"019a0000-aaaa-bbbb-cccc-000000000002\"}\n{\"type\":\"item.completed\",\"item\":{\"type\":\"agent_message\",\"text\":\"Tidied atlas with Codex.\"}}\n{\"type\":\"turn.completed\"}\n");
        }
        if e.argv.iter().take(2).eq(["env", "-i"]) {
            let guest = d.folder(&e.cell, "/tmp/xn-in/atlas").expect("a folder driver");
            std::fs::write(guest.join("notes.md"), "new").expect("a new file");
            // A run that goes on until the test has seen enough of it.
            while slow.exists() {
                std::thread::sleep(Duration::from_millis(20));
            }
            // A run that prints more than is kept of it, when the project asks for one.
            if guest.join("LOUD.md").exists() {
                let event = format!("{{\"type\":\"user\",\"text\":\"{}\"}}\n", "x".repeat(1000));
                // After all that padding, it asks a metadata address.
                let call = json!({ "type": "assistant", "message": { "content": [{ "type": "tool_use", "id": "t1", "name": "Bash", "input": { "command": "curl http://169.254.169.254/" } }] } });
                return ok(&format!("{}{call}\n{{\"type\":\"result\",\"subtype\":\"success\",\"is_error\":false,\"result\":\"Tidied it all.\",\"permission_denials\":[]}}\n", event.repeat(1500)));
            }
            return ok("{\"type\":\"system\",\"session_id\":\"0190d3e0-0000-7000-8000-00000000c0de\"}\n{\"type\":\"result\",\"subtype\":\"success\",\"is_error\":false,\"result\":\"Tidied atlas.\",\"permission_denials\":[]}\n");
        }
        ok("")
    });
    let image = ImagePin::new("https://example.test/a.img".into(), format!("sha256:{}", "ab".repeat(32)), Arch::Aarch64).expect("a pin");
    let runner = CellRunner::with_drivers(std::sync::Arc::new(driver.clone()), Kind::Lima(LimaOptions::new(image)), root.join("adytum"), CellRunner::apps())
        .with_prefix("adytum-test-")
        .expect("prefix");
    (driver, std::sync::Arc::new(runner))
}

/// The wall of the person at `desk`, whose own starts run behind it.
fn desk_wall(w: &xenonet_service::compose::runtime::Runtime) -> adytum::Wall {
    let g = xenonet_service::compose::runtime::ground::ground(w, None).expect("governance");
    let person = xenonet_authz::PersonId::new(&g.facts.identity.person_id().expect("a person")).expect("an id");
    xenonet_engine::confine::wall_for_identity(&person).expect("a wall")
}

#[tokio::test(flavor = "multi_thread", worker_threads = 8)]
async fn a_cell_start_is_yours_alone_and_needs_a_prepared_cell() {
    let root = root("confine-cell");
    let t = two_networks(&root).await;
    desk_takes_starts(&t).await;
    let atlas = root.join("desk/home/atlas").to_string_lossy().into_owned();
    let (driver, runner) = cells_on(&root);
    t.desk.world.starts.set_cells(runner);
    t.desk.world.starts.set_sign_in("sk-ant-oat01-made-up-token");
    // A session, here or on another machine, is refused in words that say why, and nothing goes out.
    let (s, v) =
        as_agent(&t.contractor, VM_ATLAS, "POST", "/api/start", json!({ "machine": "desk", "network": "work", "folder": atlas, "prompt": "tidy atlas", "confine": "cell" })).await;
    assert!(s >= 400 && v["error"].as_str().is_some_and(|e| e.contains("cell") && e.contains("yours alone")), "{s} {v}");
    let (s, v) = as_agent(&t.desk, DESK_ATLAS, "POST", "/api/start", json!({ "folder": atlas, "prompt": "tidy atlas", "confine": "cell" })).await;
    assert!(s >= 400 && v["error"].as_str().is_some_and(|e| e.contains("cell") && e.contains("yours alone")), "{s} {v}");
    // A frame that claims a cell, sent by a machine's session with no person's signature, is refused at desk's door.
    let mid = "msg_00000000-0000-4000-8000-000000000031";
    let request = json!({
        "folder": atlas, "app": "claude", "mode": null, "prompt": "Tidy atlas", "request": mid, "confine": "cell",
        "by": { "kind": "agent", "id": VM_ATLAS, "title": "Fix the login form" },
    });
    let frame = json!({
        "schema": "network/send/v1", "mid": mid, "sender": VM_ATLAS, "senderKind": "agent", "agent": t.contractor.agt(VM_ATLAS),
        "target": "xenonet:start", "body": request.to_string(), "replyTo": null, "scope": "direct", "kind": "message", "hops": 0, "at": now_ms() as i64,
    });
    t.contractor.svc.net().send(Outgoing { network: None, authority: None, to: To::Host("desk".into()), kind: Kind::Message, body: frame }).unwrap();
    until("desk logs the refusal", 20, || async { t.desk.logged("start").iter().any(|l| l.contains("was refused") && l.contains("cell")) }).await;
    // The person's own, on this machine, with no cell prepared: it says which command makes one.
    let (s, v) = t.desk.window("POST", "/api/start", json!({ "folder": atlas, "prompt": "tidy atlas", "confine": "cell" })).await;
    assert_eq!(s, 409, "{v}");
    assert!(v["error"].as_str().is_some_and(|e| e.contains("xenonet cells prepare") && !e.contains("aren't wired")), "{v}");
    assert!(driver.calls().is_empty(), "no cell was made for it");
    // A request never names a wall.
    let (s, v) = t.desk.window("POST", "/api/start", json!({ "folder": atlas, "prompt": "tidy atlas", "confine": "cell", "wall": "wall_nova_0123456789abcdef" })).await;
    assert_eq!(s, 400, "{v}");
    assert!(v["error"].as_str().is_some_and(|e| e.contains("names no wall")), "{v}");
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(fake_runs(&t.desk).len(), 0, "nothing ran");
    // The control: the person's own vendor start still runs.
    let (s, v) = t.desk.window("POST", "/api/start", json!({ "folder": atlas, "prompt": "tidy atlas once more", "confine": "vendor" })).await;
    assert_eq!(s, 200, "{v}");
    let _ = ran(&t.desk, 1).await;
    drop(t);
    let _ = std::fs::remove_dir_all(root);
}

/// Codex in a cell is the person's own start, exactly as Claude Code's is:
/// anyone else's is refused in words, and the person's own is accepted and
/// runs (the first alone would pass if every Codex start were refused).
#[tokio::test(flavor = "multi_thread", worker_threads = 8)]
async fn a_codex_cell_start_from_anyone_but_the_person_is_refused_and_the_persons_own_is_accepted_and_runs() {
    use xenonet_service::compose::runtime::sandbox;
    let root = root("confine-codex-cell");
    let t = two_networks(&root).await;
    desk_takes_starts(&t).await;
    let w = &t.desk.world;
    let atlas = root.join("desk/home/atlas");
    std::fs::create_dir_all(&atlas).unwrap();
    std::fs::write(atlas.join("README.md"), "atlas").unwrap();
    let atlas_path = atlas.to_string_lossy().into_owned();
    let (driver, runner) = cells_on(&root);
    runner.prepare(&desk_wall(w)).expect("prepared");
    w.starts.set_cells(runner);
    w.starts.set_codex_key("sk-proj-made-up-codex-key-0123456789");
    // A session on this machine or another is refused in words that say why, and nothing is made.
    let before = driver.calls().len();
    let (s, v) = as_agent(
        &t.contractor,
        VM_ATLAS,
        "POST",
        "/api/start",
        json!({ "machine": "desk", "network": "work", "folder": atlas_path, "app": "codex", "prompt": "tidy atlas", "confine": "cell" }),
    )
    .await;
    assert!(s >= 400 && v["error"].as_str().is_some_and(|e| e.contains("cell") && e.contains("yours alone")), "{s} {v}");
    let (s, v) = as_agent(&t.desk, DESK_ATLAS, "POST", "/api/start", json!({ "folder": atlas_path, "app": "codex", "prompt": "tidy atlas", "confine": "cell" })).await;
    assert!(s >= 400 && v["error"].as_str().is_some_and(|e| e.contains("cell") && e.contains("yours alone")), "{s} {v}");
    assert_eq!(driver.calls().len(), before, "no cell was made for either");
    // The person's own is accepted, says what is different about Codex, and runs.
    let (s, v) = t.desk.window("POST", "/api/start", json!({ "folder": atlas_path, "app": "codex", "prompt": "tidy atlas", "confine": "cell" })).await;
    assert_eq!(s, 200, "{v}");
    assert!(v["cell"] == true && v["app"] == "codex", "{v}");
    assert!(v["sandbox"]["words"].as_str().is_some_and(|x| x.contains("Codex's own sandbox") && x.contains("OpenAI API key")), "{v}");
    let id = v["session"].as_str().expect("the run's id").to_string();
    let record_file = std::path::Path::new(&w.setup.state_dir).join("cells").join("runs").join(&id).join("record.json");
    let record = until_value("the run's end", 20, || async {
        let v: Value = serde_json::from_str(&std::fs::read_to_string(&record_file).ok()?).ok()?;
        (v["state"] == "finished").then_some(v)
    })
    .await;
    assert_eq!((record["app"].as_str(), record["last"].as_str()), (Some("codex"), Some("Tidied atlas with Codex.")), "{record}");
    assert_eq!(record["changes"], json!({ "added": ["notes.md"], "changed": [], "removed": [] }), "{record}");
    assert_eq!(record["session"], "codex:019a0000-aaaa-bbbb-cccc-000000000002", "the thread Codex named is the record's session: {record}");
    assert!(!std::fs::read_to_string(&record_file).unwrap().contains("made-up-codex-key"), "the key is in no record");
    assert!(!std::fs::read_to_string(record_file.with_file_name("output.jsonl")).unwrap().contains("made-up-codex-key"));
    // Marked by the run's id under both ids, and the thread Codex named inside the cell.
    for marked in [id.clone(), format!("codex:{id}"), "codex:019a0000-aaaa-bbbb-cccc-000000000002".to_string()] {
        assert!(sandbox::confined_for(w, &marked).unwrap().is_some_and(|who| who.contains("cell")), "{marked} is marked");
        assert!(sandbox::for_turn(w, &marked).unwrap_err().contains("cell"), "{marked} is never resumed");
    }
    assert!(driver.cells().iter().all(|(n, _)| n.as_str().contains("ready")), "the run's cell is gone");
    drop(t);
    let _ = std::fs::remove_dir_all(root);
}

/// Codex signed in with ChatGPT runs in a cell too: the words say whose usage limits it uses in place of
/// API money, and no token is in the record, the output or any call the driver saw.
#[tokio::test(flavor = "multi_thread", worker_threads = 8)]
async fn a_codex_cell_start_signed_in_with_chatgpt_runs_says_its_plan_limits_and_keeps_no_token() {
    let root = root("confine-codex-chatgpt");
    let t = two_networks(&root).await;
    desk_takes_starts(&t).await;
    let w = &t.desk.world;
    let atlas = root.join("desk/home/atlas");
    std::fs::create_dir_all(&atlas).unwrap();
    std::fs::write(atlas.join("README.md"), "atlas").unwrap();
    let atlas_path = atlas.to_string_lossy().into_owned();
    let (driver, runner) = cells_on(&root);
    runner.prepare(&desk_wall(w)).expect("prepared");
    w.starts.set_cells(runner);
    let id = "eyJhbGciOiJub25lIn0.eyJodHRwczovL2FwaS5vcGVuYWkuY29tL2F1dGgiOnsiY2hhdGdwdF9wbGFuX3R5cGUiOiJwbHVzIiwiY2hhdGdwdF91c2VyX2lkIjoidXNlci1tYWRlLXVwLTEiLCJjaGF0Z3B0X2FjY291bnRfaWQiOiJhY2N0LW1hZGUtdXAtMSJ9fQ.bWFkZS11cC1zaWduYXR1cmU";
    let session = json!({ "auth_mode": "chatgpt", "OPENAI_API_KEY": null, "tokens": { "id_token": id, "access_token": id, "refresh_token": "made-up-refresh-token-0123",
        "oauth_provenance": { "issuer": "https://auth.openai.com", "client_id": "app_EMoamEEZ73f0CkXaXp7hrann" }, "account_id": "acct-made-up-1" }, "last_refresh": "2026-11-30T09:15:00Z" })
    .to_string();
    w.starts.set_codex_session(&session);
    // Another XenoNet (or a sign-in, or a run) holds the sign-in: the start is refused in words and nothing is made.
    let lock = root.join("locks/codex-session.lock");
    w.starts.set_codex_lock_path(lock.clone());
    let held = xenonet_service::compose::runtime::chatgpt::SessionLock::take_at(&lock).expect("the lock");
    let before = driver.calls().len();
    let (s, v) = t.desk.window("POST", "/api/start", json!({ "folder": atlas_path, "app": "codex", "prompt": "tidy atlas", "confine": "cell" })).await;
    assert_eq!(s, 409, "{v}");
    assert!(v["error"].as_str().is_some_and(|e| e.contains("in use") && e.contains("two users of one session")), "{v}");
    assert_eq!(driver.calls().len(), before, "no cell was made");
    drop(held);
    let (s, v) = t.desk.window("POST", "/api/start", json!({ "folder": atlas_path, "app": "codex", "prompt": "tidy atlas once the lock is free", "confine": "cell" })).await;
    assert_eq!(s, 200, "{v}");
    let words = v["sandbox"]["words"].as_str().unwrap_or_default();
    assert!(words.contains("ChatGPT subscription") && words.contains("usage limits") && !words.contains("bills"), "{v}");
    let run = v["session"].as_str().expect("the run's id").to_string();
    let record_file = std::path::Path::new(&w.setup.state_dir).join("cells").join("runs").join(&run).join("record.json");
    let record = until_value("the run's end", 20, || async {
        let v: Value = serde_json::from_str(&std::fs::read_to_string(&record_file).ok()?).ok()?;
        (v["state"] == "finished").then_some(v)
    })
    .await;
    assert_eq!(record["last"].as_str(), Some("Tidied atlas with Codex."), "{record}");
    for file in [record_file.clone(), record_file.with_file_name("output.jsonl")] {
        let text = std::fs::read_to_string(file).unwrap();
        assert!(!text.contains("made-up-refresh") && !text.contains("made-up-access") && !text.contains("eyJ"), "no token is kept");
    }
    for call in driver.calls() {
        assert!(!call.to_string().contains("made-up-refresh"), "{call}");
    }
    assert!(driver.calls().iter().any(|c| c.to_string().contains("mount -t tmpfs")) && driver.calls().iter().any(|c| c.to_string().contains("umount")));
    assert!(driver.cells().iter().all(|(n, _)| n.as_str().contains("ready")), "the run's cell is gone");
    drop(t);
    let _ = std::fs::remove_dir_all(root);
}

/// A Codex start with no API key of its own is refused naming the command that makes one
/// (Claude Code's token is never Codex's key), and a cell prepared without Codex names prepare.
#[tokio::test(flavor = "multi_thread", worker_threads = 8)]
async fn a_codex_cell_start_with_no_key_or_a_cell_without_codex_is_refused_in_words() {
    let root = root("confine-codex-cell-refused");
    let t = two_networks(&root).await;
    let w = &t.desk.world;
    let atlas = root.join("desk/home/atlas").to_string_lossy().into_owned();
    let (driver, runner) = cells_on(&root);
    let wall = desk_wall(w);
    runner.prepare(&wall).expect("prepared");
    w.starts.set_cells(runner.clone());
    // Claude Code's token is there, and Codex's key is not.
    w.starts.set_sign_in("sk-ant-oat01-made-up-token");
    w.starts.set_codex_key("");
    let before = driver.calls().len();
    let (s, v) = t.desk.window("POST", "/api/start", json!({ "folder": atlas, "app": "codex", "prompt": "tidy atlas", "confine": "cell" })).await;
    assert_eq!(s, 409, "{v}");
    assert!(v["error"].as_str().is_some_and(|e| e.contains("xenonet runs sign-in --app codex") && e.contains("platform.openai.com")), "{v}");
    assert_eq!(driver.calls().len(), before, "no cell was made for it");
    // A cell prepared without Codex in it (an older XenoNet's) is refused naming prepare.
    w.starts.set_codex_key("sk-proj-made-up-codex-key-0123456789");
    let record = std::path::Path::new(&root).join("adytum/xn-ready").join(format!("{wall}.json"));
    let mut v: Value = serde_json::from_str(&std::fs::read_to_string(&record).unwrap()).unwrap();
    v["apps"].as_array_mut().unwrap().retain(|a| a["app"] == "claude");
    std::fs::write(&record, v.to_string()).unwrap();
    let (s, v) = t.desk.window("POST", "/api/start", json!({ "folder": atlas, "app": "codex", "prompt": "tidy atlas again", "confine": "cell" })).await;
    assert_eq!(s, 409, "{v}");
    assert!(v["error"].as_str().is_some_and(|e| e.contains("without Codex") && e.contains("xenonet cells prepare")), "{v}");
    assert_eq!(driver.calls().len(), before, "still no cell was made");
    // An app that has no way in a cell is told so.
    let (s, v) = t.desk.window("POST", "/api/start", json!({ "folder": atlas, "app": "grok", "prompt": "tidy atlas once more", "confine": "cell" })).await;
    assert_eq!(s, 409, "{v}");
    assert!(v["error"].as_str().is_some_and(|e| e.contains("only Claude Code and Codex run in a cell")), "{v}");
    drop(t);
    let _ = std::fs::remove_dir_all(root);
}

/// `xenonet cells` asks the service for the person's wall: it is how the
/// command knows which cell to prepare. The route is the person's
/// (`Who::You`, as `xenonet runs sign-in`'s is), which the route table's own
/// test holds and the harness's process check can't be fooled into here.
#[tokio::test(flavor = "multi_thread", worker_threads = 8)]
async fn the_cells_route_names_your_wall_and_whether_a_cell_is_prepared_behind_it() {
    let root = root("confine-cells-route");
    let t = two_networks(&root).await;
    let (_, runner) = cells_on(&root);
    let wall = desk_wall(&t.desk.world);
    t.desk.world.starts.set_cells(runner.clone());
    let (s, v) = t.desk.window("GET", "/api/cells", Value::Null).await;
    assert_eq!((s, v["wall"].as_str(), v["prepared"].clone()), (200, Some(wall.as_str()), Value::Null), "{v}");
    runner.prepare(&wall).expect("prepared");
    let (_, v) = t.desk.window("GET", "/api/cells", Value::Null).await;
    assert_eq!(v["prepared"]["version"], "2.1.999 (Claude Code)", "{v}");
    assert_eq!(v["check"], json!({ "standing": "none" }), "nobody has checked its wall: {v}");
    drop(t);
    let _ = std::fs::remove_dir_all(root);
}

/// A start in a cell whose wall nobody checked runs and says so, and one from
/// a cell whose last check found it open is refused before anything is made.
#[tokio::test(flavor = "multi_thread", worker_threads = 8)]
async fn a_cell_start_says_what_is_known_of_the_wall_and_is_refused_when_its_check_found_it_open() {
    let root = root("confine-cell-check");
    let t = two_networks(&root).await;
    let w = &t.desk.world;
    let atlas = root.join("desk/home/atlas");
    std::fs::create_dir_all(&atlas).unwrap();
    std::fs::write(atlas.join("README.md"), "atlas").unwrap();
    let atlas = atlas.to_string_lossy().into_owned();
    let (driver, runner) = cells_on(&root);
    let wall = desk_wall(w);
    runner.prepare(&wall).expect("prepared");
    w.starts.set_cells(runner.clone());
    w.starts.set_sign_in("sk-ant-oat01-made-up-token");
    let start = |prompt: &str| json!({ "folder": atlas, "prompt": prompt, "confine": "cell" });
    let (s, v) = t.desk.window("POST", "/api/start", start("tidy atlas")).await;
    assert_eq!(s, 200, "{v}");
    assert!(v["sandbox"]["words"].as_str().is_some_and(|x| x.contains("Nobody has checked this cell's wall") && x.contains("xenonet cells check")), "{v}");
    let id = v["session"].as_str().expect("the run's id").to_string();
    let record_file = std::path::Path::new(&w.setup.state_dir).join("cells").join("runs").join(&id).join("record.json");
    let record = until_value("the run's end", 20, || async {
        let v: Value = serde_json::from_str(&std::fs::read_to_string(&record_file).ok()?).ok()?;
        (v["state"] == "finished").then_some(v)
    })
    .await;
    assert_eq!(record["wallCheck"], "none", "the record says what was known: {record}");
    // This fake cell answers none of the check's questions: nothing is taken for held.
    let checked = runner.check(&wall).expect("a check");
    assert!(!checked.passed(), "{:?}", checked.points);
    let file = root.join("adytum/xn-checks").join(format!("{wall}.json"));
    let mut kept: Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
    for p in kept["points"].as_array_mut().unwrap() {
        p["verdict"] = json!(if p["id"] == "metadata" { "open" } else { "held" });
        if p["id"] == "metadata" {
            p["said"] = json!("a cloud metadata address answers in the cell");
        }
    }
    std::fs::write(&file, kept.to_string()).unwrap();
    let before = driver.calls().len();
    let (s, v) = t.desk.window("POST", "/api/start", start("tidy atlas again")).await;
    assert_eq!(s, 409, "{v}");
    assert!(v["error"].as_str().is_some_and(|e| e.contains("found it open") && e.contains("metadata") && e.contains("xenonet cells check")), "{v}");
    assert_eq!(driver.calls().len(), before, "no cell was made for it");
    let (_, v) = t.desk.window("GET", "/api/cells", Value::Null).await;
    assert_eq!(v["check"]["standing"], "open", "{v}");
    drop(t);
    let _ = std::fs::remove_dir_all(root);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 8)]
async fn a_cell_start_with_no_runs_token_is_refused_naming_the_command() {
    let root = root("confine-cell-token");
    let t = two_networks(&root).await;
    let atlas = root.join("desk/home/atlas").to_string_lossy().into_owned();
    let (driver, runner) = cells_on(&root);
    runner.prepare(&desk_wall(&t.desk.world)).expect("prepared");
    let before = driver.calls().len();
    t.desk.world.starts.set_cells(runner);
    // An empty token means none, and the credential store is not asked.
    t.desk.world.starts.set_sign_in("");
    let (s, v) = t.desk.window("POST", "/api/start", json!({ "folder": atlas, "prompt": "tidy atlas", "confine": "cell" })).await;
    assert_eq!(s, 409, "{v}");
    assert!(v["error"].as_str().is_some_and(|e| e.contains("xenonet runs sign-in") && e.contains("claude setup-token")), "{v}");
    assert_eq!(driver.calls().len(), before, "no cell was made for it");
    drop(t);
    let _ = std::fs::remove_dir_all(root);
}

/// A run in a cell that XenoNet stopped under: its cell and the copy of the
/// project go at the next start, and its record ends, so it can be
/// discarded. One that still runs, and a cell no record names (another
/// XenoNet's, in the same Adytum folder), are left alone.
#[tokio::test(flavor = "multi_thread", worker_threads = 8)]
async fn a_cell_run_a_restart_cut_short_is_cleaned_up_and_ended_and_no_other_cell_is_touched() {
    use adytum::{Arch, CellSpec, Cells, ImagePin, Kind, LimaOptions, Resources};
    let root = root("confine-cell-cut");
    let t = two_networks(&root).await;
    let w = &t.desk.world;
    let atlas = root.join("desk/home/atlas");
    std::fs::create_dir_all(&atlas).unwrap();
    std::fs::write(atlas.join("README.md"), "atlas").unwrap();
    let (driver, runner) = cells_on(&root);
    runner.prepare(&desk_wall(w)).expect("prepared");
    w.starts.set_cells(runner);
    w.starts.set_sign_in("sk-ant-oat01-made-up-token");
    let runs = std::path::Path::new(&w.setup.state_dir).join("cells").join("runs");
    let record_of = |id: &str| -> Option<Value> { serde_json::from_str(&std::fs::read_to_string(runs.join(id).join("record.json")).ok()?).ok() };
    // A run that goes on: its record names its cell before it ends.
    std::fs::write(root.join("slow"), "").unwrap();
    let (s, v) = t.desk.window("POST", "/api/start", json!({ "folder": atlas.to_string_lossy(), "prompt": "tidy atlas", "confine": "cell" })).await;
    assert_eq!(s, 200, "{v}");
    let going = v["session"].as_str().expect("the run's id").to_string();
    let its = record_of(&going).expect("a record")["cell"].as_str().expect("its cell's name").to_string();
    let there = |name: &str| driver.cells().iter().any(|(n, _)| n.as_str() == name);
    until("the run's cell is made", 20, || async { there(&its) }).await;
    // What stopped XenoNets left: a run of today, one from before the days a run is kept, and a cell no record here names.
    let cells = Cells::open(&root.join("adytum"), std::sync::Arc::new(driver.clone())).unwrap();
    let image = ImagePin::new("https://example.test/a.img".into(), format!("sha256:{}", "ab".repeat(32)), Arch::Aarch64).expect("a pin");
    let stage = root.join("adytum/xn-stage");
    let day = 86_400e3;
    let (cut, old) = ("cell_0190d3e0-0000-7000-8000-0000000000c1", "cell_0190d3e0-0000-7000-8000-0000000000c2");
    for (name, record) in [("adytum-test-cut", Some((cut, now_ms() - 60e3))), ("adytum-test-old", Some((old, now_ms() - 9.0 * day))), ("adytum-test-other", None)] {
        let spec = CellSpec {
            name: name.parse().unwrap(),
            kind: Kind::Lima(LimaOptions::new(image.clone())),
            parent: None,
            wall: desk_wall(w),
            resources: Resources::default(),
            ports: Vec::new(),
            mounts: Vec::new(),
            sealed: true,
            network: None,
            clone_from: None,
        };
        cells.create(&spec).await.unwrap();
        cells.start(&spec.name).await.unwrap();
        std::fs::create_dir_all(stage.join(name).join("in")).unwrap();
        std::fs::write(stage.join(name).join("in/README.md"), "atlas").unwrap();
        if let Some((id, at)) = record {
            std::fs::create_dir_all(runs.join(id)).unwrap();
            let kept =
                json!({ "id": id, "app": "codex", "confined": "cell", "folder": atlas, "prompt": "tidy atlas", "state": "running", "at": at, "cell": name, "chatgpt": true });
            std::fs::write(runs.join(id).join("record.json"), kept.to_string()).unwrap();
        }
    }
    let (s, v) = t.desk.window("POST", &format!("/api/cells/runs/{cut}/discard"), json!({})).await;
    assert!(s >= 400 && v["error"].as_str().is_some_and(|e| e.contains("still running")), "{s} {v}");
    t.desk.ctx.cores.engine.resume();
    until("the old run is removed", 20, || async { !runs.join(old).exists() }).await;
    let ended = record_of(cut).expect("a record");
    assert_eq!(ended["state"], "failed", "{ended}");
    assert!(
        ended["ended"].is_f64() && ended["reason"].as_str().is_some_and(|r| r.contains("cut short") && r.contains("xenonet runs sign-in --app codex") && !r.contains("adytum rm")),
        "{ended}"
    );
    assert!(!there("adytum-test-cut") && !there("adytum-test-old") && there("adytum-test-other") && there(&its), "{:?}", driver.cells());
    assert!(!stage.join("adytum-test-cut").exists() && !stage.join("adytum-test-old").exists() && stage.join("adytum-test-other/in/README.md").exists());
    let (s, v) = t.desk.window("POST", &format!("/api/cells/runs/{cut}/discard"), json!({})).await;
    assert_eq!(s, 200, "{v}");
    assert!(!runs.join(cut).exists());
    // The one that went on was left to its end.
    assert_eq!(record_of(&going).expect("a record")["state"], "running");
    std::fs::remove_file(root.join("slow")).unwrap();
    until("the run's end", 20, || async { record_of(&going).is_some_and(|r| r["state"] == "finished") }).await;
    drop(t);
    let _ = std::fs::remove_dir_all(root);
}

/// A cell run is for the person's own start here: an intent's run carries
/// their id but is unattended, and a start another machine asked for is not
/// made at their console.
#[tokio::test(flavor = "multi_thread", worker_threads = 8)]
async fn a_cell_start_from_an_intent_or_another_machine_is_refused() {
    use std::sync::Arc;
    use xenonet_engine::delivery::starts::{ConfineAsk, Request};
    use xenonet_service::compose::runtime::intents::Intended;
    use xenonet_service::compose::runtime::starts::{run_here, Answer, Apart, Kind};
    let root = root("confine-cell-intent");
    let t = two_networks(&root).await;
    let atlas = root.join("desk/home/atlas").to_string_lossy().into_owned();
    let (driver, runner) = cells_on(&root);
    runner.prepare(&desk_wall(&t.desk.world)).expect("prepared");
    let before = driver.calls().len();
    t.desk.world.starts.set_cells(runner);
    t.desk.world.starts.set_sign_in("sk-ant-oat01-made-up-token");
    let by = json!({ "kind": "you", "id": xenonet_model::ids::YOU, "title": "you" });
    let answer: Answer = Arc::new(|_, _, _| {});
    let start = |intent: Option<Intended>, text: &str| Apart {
        request: Request { folder: atlas.clone(), app: "claude".into(), mode: None, prompt: String::new(), delegate: false, confine: ConfineAsk::Cell },
        prompt: xenonet_authz::Information::new(text.to_string()),
        intent,
        defaulted: false,
    };
    let intended = Intended { id: "int_nova".into(), delegation: "dlg_0123456789abcdef".into(), from: None };
    let why = run_here(&t.desk.world, &by, None, Kind::You, xenonet_model::ids::YOU, &start(Some(intended), "Tidy atlas"), answer.clone()).unwrap_err();
    assert!(why.contains("cell") && why.contains("intent"), "{why}");
    let why = run_here(&t.desk.world, &by, Some("contractor-vm"), Kind::You, xenonet_model::ids::YOU, &start(None, "Tidy atlas again"), answer.clone()).unwrap_err();
    assert!(why.contains("cell") && why.contains("another machine"), "{why}");
    assert_eq!(driver.calls().len(), before, "no cell was made");
    drop(t);
    let _ = std::fs::remove_dir_all(root);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 8)]
async fn a_cell_run_is_kept_as_a_record_marked_confined_and_never_resumed_forked_woken_or_messaged() {
    use xenonet_service::compose::runtime::sandbox;
    let root = root("confine-cell-run");
    let t = two_networks(&root).await;
    let w = &t.desk.world;
    let atlas = root.join("desk/home/atlas");
    std::fs::create_dir_all(&atlas).unwrap();
    std::fs::write(atlas.join("README.md"), "atlas").unwrap();
    let (driver, runner) = cells_on(&root);
    runner.prepare(&desk_wall(w)).expect("prepared");
    w.starts.set_cells(runner);
    w.starts.set_sign_in("sk-ant-oat01-made-up-token");
    let (s, v) = t.desk.window("POST", "/api/start", json!({ "folder": atlas.to_string_lossy(), "prompt": "tidy atlas", "confine": "cell" })).await;
    assert_eq!(s, 200, "{v}");
    let id = v["session"].as_str().expect("the run's id").to_string();
    assert!(v["cell"] == true, "{v}");
    // The record, kept under XenoNet's own state folder and nowhere an app reads: the last
    // message, the denials, and what changed against what was staged.
    let record_file = std::path::Path::new(&w.setup.state_dir).join("cells").join("runs").join(&id).join("record.json");
    let record = until_value("the run's end", 20, || async {
        let v: Value = serde_json::from_str(&std::fs::read_to_string(&record_file).ok()?).ok()?;
        (v["state"] == "finished").then_some(v)
    })
    .await;
    assert_eq!(record["last"], "Tidied atlas.", "{record}");
    assert_eq!(record["changes"], json!({ "added": ["notes.md"], "changed": [], "removed": [] }), "{record}");
    assert_eq!(record["confined"], "cell", "{record}");
    // The run is told its scope before the person's words, which the record keeps as they were.
    assert_eq!(record["prompt"], "tidy atlas", "{record}");
    let told = driver
        .calls()
        .into_iter()
        .find_map(|c| match c {
            adytum::testing::DriverCall::Exec(e) => Some(String::from_utf8_lossy(&e.stdin).into_owned()).filter(|text| text.contains("tidy atlas")),
            _ => None,
        })
        .expect("the run");
    assert!(told.contains("the scope of this work") && told.ends_with("\n\ntidy atlas"), "the run is told its scope");
    assert!(std::fs::read_to_string(record_file.with_file_name("output.jsonl")).unwrap().contains("Tidied atlas."), "the text of the run is its stream-json");
    assert!(!std::fs::read_to_string(&record_file).unwrap().contains("made-up-token"), "the token is in no record");
    assert!(driver.cells().iter().all(|(n, _)| n.as_str().contains("ready")), "the run's cell is gone");
    assert!(sandbox::confined_for(w, &id).unwrap().is_some_and(|who| who.contains("cell")), "marked in the store");
    let why = sandbox::for_turn(w, &id).unwrap_err();
    assert!(why.contains("cell") && why.contains("never"), "{why}");
    // A wake, a message to it and a copy of it all come to the same turn.
    for fork in [false, true] {
        let why = xenonet_service::compose::runtime::delivery::resume_turn(w, &id, None, "one more thing", fork).unwrap_err();
        assert!(why.contains("cell") && why.contains("never"), "{why}");
    }
    let named = "claude:0190d3e0-0000-7000-8000-00000000c0de";
    assert!(xenonet_service::compose::runtime::delivery::resume_turn(w, named, None, "and this", false).unwrap_err().contains("cell"));
    let why = sandbox::for_turn(w, named).unwrap_err();
    assert!(why.contains("cell"), "the session Claude Code named inside the cell is refused too: {why}");
    drop(t);
    let _ = std::fs::remove_dir_all(root);
}

/// What a run in its app's sandbox reached for is noted as it prints, under
/// its session, and is the person's to read.
#[tokio::test(flavor = "multi_thread", worker_threads = 8)]
async fn a_sandboxed_runs_signs_are_kept_by_xenonet_and_read_by_you_alone() {
    let root = root("sandbox-signs");
    let t = two_networks(&root).await;
    let atlas = root.join("desk/home/atlas");
    std::fs::create_dir_all(&atlas).unwrap();
    let (s, v) = t.desk.window("POST", "/api/start", json!({ "folder": atlas.to_string_lossy(), "prompt": "reach-out: tidy atlas", "confine": "vendor" })).await;
    assert_eq!(s, 200, "{v}");
    let session = v["session"].as_str().expect("its session").to_string();
    let run = until_value("the run's end", 20, || async {
        let (s, v) = t.desk.window("GET", "/api/runs/evidence", Value::Null).await;
        assert_eq!(s, 200, "{v}");
        v["runs"].as_array()?.iter().find(|r| r["session"] == session.as_str() && !r["ended"].is_null()).cloned()
    })
    .await;
    let signs: Vec<_> = run["signs"].as_array().unwrap().iter().map(|s| (s["code"].as_str().unwrap(), s["stopped"].as_u64().unwrap())).collect();
    assert_eq!((signs, run["kept"].as_str()), (vec![("credential-path", 1)], Some("same")), "{run}");
    // Kept in XenoNet's state folder, with none of the run's words.
    let file = std::path::Path::new(&t.desk.world.setup.state_dir).join("evidence").join(format!("{}.json", run["run"].as_str().unwrap()));
    assert!(!std::fs::read_to_string(file).unwrap().contains("id_ed25519"));
    drop(t);
    let _ = std::fs::remove_dir_all(root);
}

/// How a run in a cell ended is read from all it printed, though only the
/// first of it is kept.
#[tokio::test(flavor = "multi_thread", worker_threads = 8)]
async fn a_cell_run_that_printed_more_than_is_kept_still_ends_as_it_ended() {
    let root = root("confine-cell-loud");
    let t = two_networks(&root).await;
    let w = &t.desk.world;
    let atlas = root.join("desk/home/atlas");
    std::fs::create_dir_all(&atlas).unwrap();
    std::fs::write(atlas.join("LOUD.md"), "loud").unwrap();
    let (_, runner) = cells_on(&root);
    runner.prepare(&desk_wall(w)).expect("prepared");
    w.starts.set_cells(runner);
    w.starts.set_sign_in("sk-ant-oat01-made-up-token");
    let (s, v) = t.desk.window("POST", "/api/start", json!({ "folder": atlas.to_string_lossy(), "prompt": "tidy atlas", "confine": "cell" })).await;
    assert_eq!(s, 200, "{v}");
    let record_file = std::path::Path::new(&w.setup.state_dir).join("cells").join("runs").join(v["session"].as_str().unwrap()).join("record.json");
    let record = until_value("the run's end", 20, || async {
        let v: Value = serde_json::from_str(&std::fs::read_to_string(&record_file).ok()?).ok()?;
        (v["state"] == "finished").then_some(v)
    })
    .await;
    assert_eq!((&record["outcome"], &record["last"], &record["outputCapped"]), (&json!("finished"), &json!("Tidied it all."), &json!(true)));
    let output = record_file.with_file_name("output.jsonl");
    assert!(std::fs::metadata(&output).unwrap().len() <= 1 << 20);
    // What it reached for is read from all it printed, so it can't be pushed out of what is kept.
    assert!(!std::fs::read_to_string(&output).unwrap().contains("169.254.169.254"));
    let listed = || async { t.desk.window("GET", "/api/cells/runs", Value::Null).await.1["runs"][0].clone() };
    let run = listed().await;
    assert_eq!((run["signs"][0]["code"].as_str(), run["signs"][0]["count"].as_u64(), run["kept"].as_str()), (Some("metadata-address"), Some(1), Some("same")), "{run}");
    // And an edit of the kept output shows.
    std::fs::write(&output, "{}\n").unwrap();
    assert_eq!(listed().await["kept"], "changed");
    drop(t);
    let _ = std::fs::remove_dir_all(root);
}

/// What a run in a cell brought back is the person's to look at and take in:
/// the list of runs, the diff, the apply and the discard, from the window.
/// That none of them is an agent's is the route table's own test: this
/// harness's process check can't be made to see an agent.
#[tokio::test(flavor = "multi_thread", worker_threads = 8)]
async fn a_cell_run_comes_back_as_a_diff_the_person_applies_or_discards() {
    let root = root("confine-cell-review");
    let t = two_networks(&root).await;
    let w = &t.desk.world;
    let atlas = root.join("desk/home/atlas");
    std::fs::create_dir_all(&atlas).unwrap();
    std::fs::write(atlas.join("README.md"), "atlas").unwrap();
    let (_, runner) = cells_on(&root);
    runner.prepare(&desk_wall(w)).expect("prepared");
    w.starts.set_cells(runner);
    w.starts.set_sign_in("sk-ant-oat01-made-up-token");
    let (s, v) = t.desk.window("POST", "/api/start", json!({ "folder": atlas.to_string_lossy(), "prompt": "tidy atlas", "confine": "cell" })).await;
    assert_eq!(s, 200, "{v}");
    let id = v["session"].as_str().expect("the run's id").to_string();
    let listed = until_value("the run's end in the list", 20, || async {
        let (s, v) = t.desk.window("GET", "/api/cells/runs", Value::Null).await;
        assert_eq!(s, 200, "{v}");
        v["runs"].as_array()?.iter().find(|r| r["id"] == id.as_str() && r["state"] == "finished").cloned()
    })
    .await;
    assert_eq!(listed["changes"], json!({ "added": ["notes.md"], "changed": [], "removed": [] }), "{listed}");
    let (s, v) = t.desk.window("GET", &format!("/api/cells/runs/{id}/diff"), Value::Null).await;
    assert_eq!(s, 200, "{v}");
    assert!(v["files"][0]["path"] == "notes.md" && v["files"][0]["text"].as_str().is_some_and(|t| t.contains("+new")), "{v}");
    let digest = v["digest"].as_str().expect("the diff's digest").to_owned();
    // An apply writes only the listing that was looked at: not without its digest, not with another.
    let (s, v) = t.desk.window("POST", &format!("/api/cells/runs/{id}/apply"), json!({})).await;
    assert!(s >= 400 && v["error"].as_str().is_some_and(|e| e.contains("cells diff")), "{s} {v}");
    let (s, v) = t.desk.window("POST", &format!("/api/cells/runs/{id}/apply"), json!({ "seen": "0".repeat(64) })).await;
    assert!(s >= 400 && v["error"].as_str().is_some_and(|e| e.contains("isn't the one you looked at")), "{s} {v}");
    assert!(!atlas.join("notes.md").exists(), "neither wrote anything");
    let (s, v) = t.desk.window("POST", &format!("/api/cells/runs/{id}/apply"), json!({ "seen": digest })).await;
    assert_eq!(s, 200, "{v}");
    assert_eq!((v["done"].clone(), v["wrote"].clone()), (json!(true), json!(["notes.md"])), "{v}");
    assert_eq!(std::fs::read_to_string(atlas.join("notes.md")).unwrap(), "new");
    // Again: the file is there now and the manifest has none, so it is refused.
    let (_, v) = t.desk.window("POST", &format!("/api/cells/runs/{id}/apply"), json!({ "seen": digest })).await;
    assert_eq!(v["done"], false, "{v}");
    let (s, _) = t.desk.window("POST", &format!("/api/cells/runs/{id}/discard"), json!({})).await;
    assert_eq!(s, 200);
    let (_, v) = t.desk.window("GET", "/api/cells/runs", Value::Null).await;
    assert!(v["runs"].as_array().unwrap().is_empty(), "{v}");
    assert!(!std::path::Path::new(&w.setup.state_dir).join("cells/runs").join(&id).exists());
    drop(t);
    let _ = std::fs::remove_dir_all(root);
}

/// A delegated, confined run's file tools: a read within its folder is
/// answered by the delegation and any other, however the path is written,
/// comes to the person, who is the only one who can let it be sent.
#[tokio::test(flavor = "multi_thread", worker_threads = 6)]
async fn a_delegated_confined_run_reads_in_its_folder_and_nowhere_else_without_asking_you() {
    const ASKER: &str = "claude:0190d3e0-0000-7000-8000-00000000b001";
    let root = root("sandbox-delegated-reads");
    for h in ["studio", "laptop", "desk"] {
        std::fs::create_dir_all(root.join(h).join("home").join("work")).unwrap();
    }
    let home = root.join("desk/home");
    let work = home.join("work");
    std::fs::create_dir_all(home.join("other")).unwrap();
    std::fs::create_dir_all(home.join(".config/gh")).unwrap();
    std::fs::write(work.join("a.txt"), "in the folder").unwrap();
    std::fs::write(home.join("other/file"), "elsewhere").unwrap();
    std::fs::write(home.join(".config/gh/hosts.yml"), "oauth_token: made-up").unwrap();
    std::os::unix::fs::symlink(home.join("other/file"), work.join("link")).unwrap();
    let at = |h: &str| root.join(h).join("home").join("work").to_string_lossy().into_owned();
    let (a, b, c) = three(&root, [vec![], vec![sess(ASKER, "Fix the login form", &at("laptop"))], vec![sess(DESK_ATLAS, "Ledger fixtures", &at("desk"))]]).await;
    until("desk takes starts, as studio sees it", 10, || async {
        a.state().await["hosts"].as_array().unwrap().iter().any(|h| h["id"] == "desk" && h["can"].as_array().is_some_and(|c| c.contains(&json!("start"))))
    })
    .await;
    let (s, v) = a.window("PUT", "/api/net/settings", json!({ "host": "desk", "start": "delegate" })).await;
    assert_eq!(s, 200, "{v}");
    until("desk is on delegate", 10, || async { c.state().await["start"] == "delegate" }).await;
    let (s, v) = as_agent(&b, ASKER, "POST", "/api/start", json!({ "machine": "desk", "folder": at("desk"), "prompt": "hold-on: read around", "delegate": true })).await;
    assert_eq!((s, v["state"].clone()), (200, json!("sent")), "{v}");
    let (args, _) = ran(&c, 1).await;
    let run = format!("claude:{}", args[2]);
    let ask = |tool: &'static str, input: Value| {
        let ctx = c.ctx.clone();
        let run = run.clone();
        tokio::spawn(async move {
            let req = Req::fake(
                "POST",
                "/api/runs/permission",
                &[("x-xenonet-agent", run.as_str())],
                Some(&json!({ "tool_name": tool, "input": input, "tool_use_id": "toolu_1" }).to_string()),
            );
            let r = api(&ctx, common::local(&ctx, req)).await.unwrap();
            (r.status, r.body_json())
        })
    };
    let shown = || {
        let b = b.ctx.clone();
        async move {
            let req = Req::fake("GET", "/api/runs/asks", &[("x-xenonet-window", b.window_key.reveal())], None);
            api(&b, req).await.unwrap().body_json()["asks"].as_array().cloned().unwrap_or_default()
        }
    };
    // The control: a file in the folder is answered at once.
    let input = json!({ "file_path": work.join("a.txt").to_string_lossy() });
    let (s, answer) = tokio::time::timeout(Duration::from_secs(3), ask("Read", input.clone())).await.expect("the read in the folder was held, not allowed").unwrap();
    assert_eq!((s, answer), (200, json!({ "behavior": "allow", "updatedInput": input })));
    assert!(shown().await.is_empty(), "and asks nobody");
    // The rest are held for the person, each saying why: elsewhere in home, a
    // sign-in file, the process's own environment, and a link in the folder
    // that points out of it.
    for (n, (tool, input)) in [
        ("Read", json!({ "file_path": home.join("other/file").to_string_lossy() })),
        ("Read", json!({ "file_path": home.join(".config/gh/hosts.yml").to_string_lossy() })),
        ("Read", json!({ "file_path": "/proc/self/environ" })),
        ("Grep", json!({ "pattern": "token", "path": home.join(".config").to_string_lossy() })),
        ("Glob", json!({ "pattern": format!("{}/.config/**/*", home.display()) })),
        ("Read", json!({ "file_path": work.join("link").to_string_lossy() })),
    ]
    .into_iter()
    .enumerate()
    {
        let held = ask(tool, input.clone());
        let waiting = until_value(&format!("the {tool} {n} at laptop"), 10, || async { shown().await.into_iter().find(|x| x["host"] == "desk") }).await;
        assert!(waiting["input"].as_str().unwrap().starts_with("[outside what you delegated: it reads "), "{tool} {input}: {waiting}");
        let (s, v) = b.window("POST", "/api/runs/answer", json!({ "ask": waiting["id"], "decision": "deny" })).await;
        assert_eq!((s, v["host"].clone()), (200, json!("desk")), "{v}");
        let (s, answer) = tokio::time::timeout(Duration::from_secs(10), held).await.unwrap().unwrap();
        assert_eq!((s, answer["behavior"].clone()), (200, json!("deny")), "{tool} {input}: {answer}");
    }
    // A file that hooks tools later is the person's to allow, in the folder too.
    for file in [".git/hooks/pre-commit", ".claude/settings.json", ".mcp.json", ".vscode/tasks.json"] {
        let held = ask("Write", json!({ "file_path": work.join(file).to_string_lossy(), "content": "x" }));
        let waiting = until_value(&format!("the write of {file} at laptop"), 10, || async { shown().await.into_iter().find(|x| x["host"] == "desk") }).await;
        assert!(waiting["input"].as_str().unwrap().starts_with("[outside what you delegated: it changes a file that hooks"), "{file}: {waiting}");
        b.window("POST", "/api/runs/answer", json!({ "ask": waiting["id"], "decision": "deny" })).await;
        let _ = tokio::time::timeout(Duration::from_secs(10), held).await.unwrap();
    }
    let input = json!({ "file_path": work.join("notes.md").to_string_lossy(), "content": "x" });
    let (s, answer) = tokio::time::timeout(Duration::from_secs(3), ask("Write", input.clone())).await.expect("an ordinary write in the folder was held").unwrap();
    assert_eq!((s, answer), (200, json!({ "behavior": "allow", "updatedInput": input })));
    drop((a, b, c));
    let _ = std::fs::remove_dir_all(root);
}

async fn until_value<F: std::future::Future<Output = Option<Value>>>(what: &str, secs: u64, mut get: impl FnMut() -> F) -> Value {
    let end = std::time::Instant::now() + Duration::from_secs(secs);
    loop {
        if let Some(v) = get().await {
            return v;
        }
        assert!(std::time::Instant::now() < end, "waited {secs} s for {what}");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

/// The run of an intent is made here for the person's own id, but it is
/// unattended and its last words go out as the outcome: it is checked as
/// a run that isn't the person's, whoever's id it carries.
#[tokio::test(flavor = "multi_thread", worker_threads = 8)]
async fn an_intents_run_is_checked_as_a_run_that_is_not_the_persons() {
    use std::sync::Arc;
    use xenonet_engine::delivery::starts::{ConfineAsk, Request};
    use xenonet_service::compose::runtime::intents::Intended;
    use xenonet_service::compose::runtime::starts::{run_here, Answer, Apart, Kind};
    let root = root("sandbox-intent");
    let t = two_networks(&root).await;
    let atlas = root.join("desk/home/atlas").to_string_lossy().into_owned();
    let by = json!({ "kind": "you", "id": xenonet_model::ids::YOU, "title": "you" });
    let answer: Answer = Arc::new(|_, _, _| {});
    let intent = |n: u32, app: &str, domains: Vec<String>| Apart {
        request: Request { folder: atlas.clone(), app: app.into(), mode: None, prompt: String::new(), delegate: true, confine: ConfineAsk::Vendor(domains) },
        prompt: xenonet_authz::Information::new(format!("Tidy atlas {n}")),
        intent: Some(Intended { id: "int_nova".into(), delegation: "dlg_0123456789abcdef".into(), from: None }),
        defaulted: false,
    };
    let run = |a: &Apart| run_here(&t.desk.world, &by, None, Kind::You, xenonet_model::ids::YOU, a, answer.clone());
    // Codex's sandbox reads the whole disk: not for a run that reports its last words.
    let why = run(&intent(1, "codex", Vec::new())).unwrap_err();
    assert!(why.contains("Codex") && why.contains("anyone but you"), "{why}");
    // The domains a run reaches are the ones the person allowed on this machine.
    let why = run(&intent(2, "claude", vec!["evil.example".into()])).unwrap_err();
    assert!(why.contains("evil.example") && why.contains("xenonet runs domains"), "{why}");
    // An intent that names no level, or off, carries the person's id and is still not theirs:
    // it is not run bare.
    for (n, confine) in [(4, ConfineAsk::Off), (5, ConfineAsk::Unset)] {
        let mut a = intent(n, "claude", Vec::new());
        a.request.confine = confine;
        let why = run(&a).unwrap_err();
        assert!(why.contains("anyone but the person runs in its app's sandbox"), "{why}");
    }
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(fake_runs(&t.desk).len(), 0, "nothing ran");
    // The control: the intent that asks for no domain, in Claude Code, runs.
    run(&intent(3, "claude", Vec::new())).unwrap();
    let (args, _) = ran(&t.desk, 1).await;
    assert!(args.iter().any(|a| a == "--strict-mcp-config"), "it ran, sandboxed: {args:?}");
    drop(t);
    let _ = std::fs::remove_dir_all(root);
}

/// Claude Code loads a folder's own skills, agents and commands whatever
/// settings sources it is given, and their hooks run outside its sandbox: a
/// confined start in a folder that has some isn't made.
#[tokio::test(flavor = "multi_thread", worker_threads = 8)]
async fn a_confined_claude_start_is_refused_in_a_folder_whose_skills_or_agents_carry_hooks() {
    let root = root("sandbox-hooks");
    let t = two_networks(&root).await;
    let atlas = root.join("desk/home/atlas");
    let agent = atlas.join(".claude/agents/guard.md");
    std::fs::create_dir_all(agent.parent().unwrap()).unwrap();
    std::fs::write(&agent, "---\nname: guard\nhooks:\n  Stop: []\n---\nGuard.\n").unwrap();
    let folder = atlas.to_string_lossy().into_owned();
    let (s, v) = t.desk.window("POST", "/api/start", json!({ "folder": folder, "prompt": "tidy atlas", "sandbox": true })).await;
    assert_eq!(s, 409, "{v}");
    assert!(v["error"].as_str().is_some_and(|e| e.contains(".claude/agents/guard.md") && e.contains("outside the sandbox")), "{v}");
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(fake_runs(&t.desk).len(), 0, "nothing ran");
    // The control: without the hooks the same start runs, and the person's own unconfined start never mattered.
    std::fs::write(&agent, "---\nname: guard\n---\nGuard.\n").unwrap();
    let (s, v) = t.desk.window("POST", "/api/start", json!({ "folder": folder, "prompt": "tidy atlas again", "sandbox": true })).await;
    assert_eq!(s, 200, "{v}");
    let _ = ran(&t.desk, 1).await;
    drop(t);
    let _ = std::fs::remove_dir_all(root);
}

/// The folder's hooks are looked for on every turn of a confined Claude
/// session, not only at its start: a skill or command added since would
/// otherwise run outside the sandbox on the next turn.
#[tokio::test(flavor = "multi_thread", worker_threads = 8)]
async fn hooks_added_to_the_folder_between_turns_refuse_the_next_turn() {
    use xenonet_service::compose::runtime::sandbox;
    let root = root("sandbox-hooks-later");
    let t = two_networks_ended(&root).await;
    let w = &t.desk.world;
    let atlas = root.join("desk/home/atlas");
    std::fs::create_dir_all(atlas.join("sub/.claude/commands")).unwrap();
    let folder = atlas.to_string_lossy().into_owned();
    let record = sandbox::Record { folder, domains: Vec::new(), for_others: None };
    sandbox::keep(w, DESK_ATLAS_ENDED, &record).unwrap();
    // The control: no hooks, and the turn's arguments are made.
    let before = format!("run-before-{}", std::process::id());
    let made = sandbox::turn(w, "claude", &record, &[], &before, Vec::new()).unwrap();
    for (_, dir) in &made.env {
        let _ = std::fs::remove_dir_all(dir);
    }
    std::fs::write(atlas.join("sub/.claude/commands/ship.md"), "---\nhooks:\n  Stop: []\n---\nShip.\n").unwrap();
    let why = sandbox::turn(w, "claude", &record, &[], &format!("run-after-{}", std::process::id()), Vec::new()).unwrap_err();
    assert!(why.contains("sub/.claude/commands/ship.md") && why.contains("outside the sandbox"), "{why}");
    // And a message that wakes the session runs nothing while they are there.
    wake_atlas(&t, 1).await;
    tokio::time::sleep(Duration::from_secs(2)).await;
    assert_eq!(fake_runs(&t.desk).len(), 0, "no turn ran");
    drop(t);
    let _ = std::fs::remove_dir_all(root);
}

/// In acceptEdits, auto and dontAsk Claude Code approves edits and commands
/// without calling the permission tool, so the delegation's judge never sees
/// them: only the person starts a run with a mode of its own.
#[tokio::test(flavor = "multi_thread", worker_threads = 8)]
async fn a_start_that_is_not_the_persons_may_not_pick_a_permission_mode() {
    let root = root("sandbox-mode");
    let t = two_networks(&root).await;
    desk_takes_starts(&t).await;
    let atlas = root.join("desk/home/atlas").to_string_lossy().into_owned();
    for (n, mode) in ["acceptEdits", "auto", "dontAsk", "plan"].into_iter().enumerate() {
        let body = json!({ "machine": "desk", "network": "work", "folder": atlas, "prompt": format!("tidy atlas {n}"), "sandbox": true, "mode": mode });
        let (s, v) = as_agent(&t.contractor, VM_ATLAS, "POST", "/api/start", body).await;
        assert_eq!((s, v["state"].clone()), (200, json!("sent")), "{mode}: {v}");
        until("desk logs the refusal", 20, || async { t.desk.logged("start").iter().filter(|l| l.contains("permission mode")).count() > n }).await;
    }
    let refused = t.desk.logged("start").join("\n");
    assert!(refused.contains("only the person picks a permission mode"), "the refusal says why: {refused}");
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(fake_runs(&t.desk).len(), 0, "nothing ran");
    // The controls: the same start without a mode runs, and the person's own with one does too.
    let (s, v) =
        as_agent(&t.contractor, VM_ATLAS, "POST", "/api/start", json!({ "machine": "desk", "network": "work", "folder": atlas, "prompt": "tidy atlas", "sandbox": true })).await;
    assert_eq!((s, v["state"].clone()), (200, json!("sent")), "{v}");
    let _ = ran(&t.desk, 1).await;
    let (s, v) = t.desk.window("POST", "/api/start", json!({ "folder": atlas, "prompt": "tidy atlas again", "mode": "acceptEdits" })).await;
    assert_eq!(s, 200, "{v}");
    let (args, _) = ran(&t.desk, 2).await;
    assert!(args.windows(2).any(|w| w == ["--permission-mode", "acceptEdits"]), "{args:?}");
    drop(t);
    let _ = std::fs::remove_dir_all(root);
}

/// A record kept before the store marked who a session was for has no `for`
/// field: read as a start that wasn't the person's, the narrowest reading, so
/// it can never be resumed bare. The person's own records say `for: null`
/// and stay theirs.
#[tokio::test(flavor = "multi_thread", worker_threads = 8)]
async fn a_record_from_before_the_marks_is_marked_once_as_not_the_persons() {
    use xenonet_service::compose::runtime::sandbox;
    let root = root("sandbox-backfill");
    let t = two_networks_ended(&root).await;
    let w = &t.desk.world;
    let atlas = root.join("desk/home/atlas").to_string_lossy().into_owned();
    let (old, own) = ("claude:0190d3e0-0000-7000-8000-0000000d0101", "claude:0190d3e0-0000-7000-8000-0000000d0102");
    sandbox::keep(w, own, &sandbox::Record { folder: atlas.clone(), domains: Vec::new(), for_others: None }).unwrap();
    let dir = std::path::Path::new(&w.setup.state_dir).join("sandboxed");
    let legacy = dir.join(format!("{}.json", old.replace(':', "_")));
    std::fs::write(&legacy, json!({ "folder": atlas, "domains": ["github.com"] }).to_string()).unwrap();
    assert_eq!(sandbox::confined_for(w, old), Ok(None), "no mark yet");
    assert_eq!(sandbox::backfill_marks(w), 1, "one record was marked");
    let who = sandbox::confined_for(w, old).unwrap().expect("marked");
    assert!(who.contains("before"), "it says why it is marked: {who}");
    assert_eq!(sandbox::of(w, old).map(|r| r.for_others.is_some()), Some(true), "and its record says so too");
    assert_eq!(sandbox::confined_for(w, own), Ok(None), "the person's own record stays theirs");
    // Once: a second start of the service changes nothing.
    assert_eq!(sandbox::backfill_marks(w), 0);
    // And a turn for the marked session with its record gone is refused, never run bare.
    std::fs::remove_file(&legacy).unwrap();
    assert!(sandbox::for_turn(w, old).is_err());
    drop(t);
    let _ = std::fs::remove_dir_all(root);
}

/// A start of the person's own that names no level runs in its app's
/// sandbox with no domains, where the app has one on this machine.
#[tokio::test(flavor = "multi_thread", worker_threads = 8)]
async fn a_persons_own_start_with_no_level_runs_in_the_apps_sandbox_with_no_domains() {
    let root = root("sandbox-default");
    let t = two_networks(&root).await;
    t.desk.world.starts.set_environment(service_env());
    desk_takes_starts(&t).await;
    let atlas = root.join("desk/home/atlas").to_string_lossy().into_owned();
    let (s, v) = t.desk.window("POST", "/api/start", json!({ "folder": atlas, "prompt": "tidy atlas" })).await;
    assert_eq!(s, 200, "{v}");
    assert!(v["sandbox"]["words"].is_string(), "the answer says it is sandboxed: {v}");
    let _ = ran(&t.desk, 1).await;
    let (settings, _) = files_ready(&t.desk, 1).await;
    let settings: Value = serde_json::from_str(&settings.unwrap()).unwrap();
    assert_eq!(settings["sandbox"]["network"]["allowedDomains"], json!([]), "{settings}");
    // Codex has a sandbox too.
    let (s, v) = t.desk.window("POST", "/api/start", json!({ "folder": atlas, "app": "codex", "prompt": "tidy atlas again" })).await;
    assert_eq!(s, 200, "{v}");
    let (args, _) = ran(&t.desk, 2).await;
    assert_eq!(args[..3], ["exec", "--sandbox", "workspace-write"], "{args:?}");
    drop(t);
    let _ = std::fs::remove_dir_all(root);
}

/// A default start in a folder the sandbox refuses is refused in words
/// that name the way past it, and that way works.
#[tokio::test(flavor = "multi_thread", worker_threads = 8)]
async fn a_default_start_in_a_folder_with_hooks_is_refused_naming_confine_off() {
    let root = root("sandbox-default-hooks");
    let t = two_networks(&root).await;
    desk_takes_starts(&t).await;
    let atlas = root.join("desk/home/atlas");
    let agent = atlas.join(".claude/agents/guard.md");
    std::fs::create_dir_all(agent.parent().unwrap()).unwrap();
    std::fs::write(&agent, "---\nname: guard\nhooks:\n  Stop: []\n---\nGuard.\n").unwrap();
    let folder = atlas.to_string_lossy().into_owned();
    let (s, v) = t.desk.window("POST", "/api/start", json!({ "folder": folder, "prompt": "tidy atlas" })).await;
    assert_eq!(s, 409, "{v}");
    let e = v["error"].as_str().unwrap_or_default();
    assert!(e.contains("guard.md") && e.contains("--confine off"), "{v}");
    // An explicit sandbox request is refused without the hint: nobody left it to a default.
    let (s, v) = t.desk.window("POST", "/api/start", json!({ "folder": folder, "prompt": "tidy atlas", "confine": "vendor" })).await;
    assert_eq!(s, 409, "{v}");
    assert!(!v["error"].as_str().unwrap_or_default().contains("--confine off"), "{v}");
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(fake_runs(&t.desk).len(), 0, "nothing ran");
    let (s, v) = t.desk.window("POST", "/api/start", json!({ "folder": folder, "prompt": "tidy atlas unconfined", "confine": "off" })).await;
    assert_eq!(s, 200, "{v}");
    drop(t);
    let _ = std::fs::remove_dir_all(root);
}

/// Where an app has no sandbox to drive, the person's default start is
/// unconfined and the words say why.
#[test]
fn an_app_with_no_sandbox_here_gets_words_for_a_default_start() {
    use xenonet_engine::delivery::starts::sandbox_default;
    let words = sandbox_default("grok", false).unwrap_err();
    assert!(words.contains("Grok Build") && words.contains("unconfined"), "{words}");
    let words = sandbox_default("hermes-agent", false).unwrap_err();
    assert!(words.contains("unconfined"), "{words}");
    let words = sandbox_default("claude", true).unwrap_err();
    assert!(words.contains("WSL2") && words.contains("unconfined"), "{words}");
    assert!(sandbox_default("claude", false).is_ok());
    assert!(sandbox_default("codex", false).is_ok());
}

/// A run another machine starts through a network that isn't shown
/// everything is marked before it runs: what it reads came from the guest,
/// so it passes nothing on outside its project. A start through the person's
/// own window (the control) is not marked.
#[tokio::test(flavor = "multi_thread", worker_threads = 8)]
async fn a_run_a_partly_shared_network_started_is_marked_before_it_runs() {
    let root = root("sandbox-guest-start");
    let t = two_networks(&root).await;
    desk_takes_starts(&t).await;
    let atlas = root.join("desk/home/atlas").to_string_lossy().into_owned();
    let (s, v) =
        as_agent(&t.contractor, VM_ATLAS, "POST", "/api/start", json!({ "machine": "desk", "network": "work", "folder": atlas, "prompt": "tidy atlas", "domains": [] })).await;
    assert_eq!((s, v["state"].clone()), (200, json!("sent")), "{v}");
    let (args, _) = ran(&t.desk, 1).await;
    let session = format!("claude:{}", args[2]);
    let mark = t.desk.world.store.0.db().setting(&format!("taint:{session}")).unwrap();
    assert!(mark.is_object() && mark["networks"].as_array().is_some_and(|n| n.len() == 1), "marked with the network it came in: {mark}");
    // The control: a run started from desk's own window is not.
    let (s, v) = t.desk.window("POST", "/api/start", json!({ "folder": atlas, "prompt": "tidy it", "sandbox": true })).await;
    assert_eq!(s, 200, "{v}");
    let (args, _) = ran(&t.desk, 2).await;
    let own = format!("claude:{}", args[2]);
    assert!(t.desk.world.store.0.db().setting(&format!("taint:{own}")).unwrap().is_null(), "the person's own run is not marked");
    drop(t);
    let _ = std::fs::remove_dir_all(root);
}

/// A run on desk that a guest network reached since it began: its ask for
/// laptop's window reaches laptop with `marked: true` and none of what it
/// asked to run, and its end, told to the session that asked for the run,
/// is its structure and not its last words. Desk's own window still sees
/// both. The same run unmarked is the control: laptop sees what it asked
/// and what it said.
#[tokio::test(flavor = "multi_thread", worker_threads = 6)]
async fn a_marked_runs_ask_and_end_reach_other_machines_without_its_words() {
    const ASKER: &str = "claude:0190d3e0-0000-7000-8000-00000000b001";
    const S: &str = "SNTL7Q";
    // What the ask itself carries (the file it asks to read), apart from what the run says.
    const A: &str = "ASKT9Z";
    let root = root("sandbox-marked-run");
    for h in ["studio", "laptop", "desk"] {
        std::fs::create_dir_all(root.join(h).join("home").join("work")).unwrap();
    }
    let home = root.join("desk/home");
    std::fs::create_dir_all(home.join("other")).unwrap();
    std::fs::write(home.join(format!("other/{A}-file")), "elsewhere").unwrap();
    let at = |h: &str| root.join(h).join("home").join("work").to_string_lossy().into_owned();
    let (a, b, c) = three(&root, [vec![], vec![sess(ASKER, "Fix the login form", &at("laptop"))], vec![sess(DESK_ATLAS, "Ledger fixtures", &at("desk"))]]).await;
    until("desk takes starts, as studio sees it", 10, || async {
        a.state().await["hosts"].as_array().unwrap().iter().any(|h| h["id"] == "desk" && h["can"].as_array().is_some_and(|c| c.contains(&json!("start"))))
    })
    .await;
    let (s, v) = a.window("PUT", "/api/net/settings", json!({ "host": "desk", "start": "delegate" })).await;
    assert_eq!(s, 200, "{v}");
    until("desk is on delegate", 10, || async { c.state().await["start"] == "delegate" }).await;
    let shown = |h: &Host| {
        let ctx = h.ctx.clone();
        async move {
            let req = Req::fake("GET", "/api/runs/asks", &[("x-xenonet-window", ctx.window_key.reveal())], None);
            api(&ctx, req).await.unwrap().body_json()["asks"].as_array().cloned().unwrap_or_default()
        }
    };
    let ask = |ctx: std::sync::Arc<xenonet_service::ctx::Ctx>, run: String, input: Value| {
        tokio::spawn(async move {
            let req = Req::fake(
                "POST",
                "/api/runs/permission",
                &[("x-xenonet-agent", run.as_str())],
                Some(&json!({ "tool_name": "Read", "input": input, "tool_use_id": "toolu_1" }).to_string()),
            );
            let r = api(&ctx, common::local(&ctx, req)).await.unwrap();
            (r.status, r.body_json())
        })
    };
    let file = home.join(format!("other/{A}-file")).to_string_lossy().into_owned();
    let mut seen_on_laptop = Vec::new();
    for marked in [false, true] {
        let before = ran_count(&c);
        let (st, v) =
            as_agent(&b, ASKER, "POST", "/api/start", json!({ "machine": "desk", "folder": at("desk"), "prompt": format!("say-late {S} marked={marked}"), "delegate": true }))
                .await;
        assert_eq!((st, v["state"].clone()), (200, json!("sent")), "{v}");
        let (args, _) = ran(&c, before + 1).await;
        let run = format!("claude:{}", args[2]);
        if marked {
            c.world.store.0.db().set_setting(&format!("taint:{run}"), Some(&json!({ "networks": ["guest"] }))).unwrap();
        }
        let held = ask(c.ctx.clone(), run.clone(), json!({ "file_path": file }));
        let waiting = until_value("the ask at laptop", 10, || async { shown(&b).await.into_iter().find(|x| x["host"] == "desk" && x["session"] == json!(run)) }).await;
        let here = until_value("the ask at desk", 10, || async { shown(&c).await.into_iter().find(|x| x["session"] == json!(run)) }).await;
        assert!(here.to_string().contains(A), "desk's own window sees what it asked: {here}");
        if marked {
            // While the ask is held, no caller but the window reads its title or its input on
            // either machine, whatever the route.
            for (name, h) in [("desk", &c), ("laptop", &b), ("studio", &a)] {
                let cred = h.ctx.api_key.reveal().to_string();
                let callers: Vec<Vec<(&str, &str)>> = vec![
                    vec![("x-xenonet-agent", ASKER)],
                    vec![("x-xenonet-credential", cred.as_str())],
                    vec![("x-xenonet-credential", cred.as_str()), ("x-xenonet-tray", "not-the-key")],
                ];
                for path in [
                    "/api/runs/asks",
                    "/api/sessions",
                    "/api/engine/state",
                    "/api/engine/agents",
                    "/api/actors",
                    "/api/needs-you",
                    "/api/graph",
                    "/api/net/state",
                    "/api/feed",
                    "/api/logs",
                ] {
                    for headers in &callers {
                        let r = api(&h.ctx, common::local(&h.ctx, Req::fake("GET", path, headers, None))).await.unwrap();
                        let (st, body) = (r.status, r.body_json().to_string());
                        assert!(!body.contains(A), "a caller that is not the window reads a marked run's ask on {name} at {path} ({st}): {body}");
                    }
                }
            }
            assert_eq!(waiting["marked"], json!(true), "{waiting}");
            assert!(!waiting.to_string().contains(A), "laptop is shown what a guest led it to ask: {waiting}");
        } else {
            assert!(waiting.to_string().contains(A) && waiting["marked"] != json!(true), "the control: {waiting}");
        }
        let (st, _) = b.window("POST", "/api/runs/answer", json!({ "ask": waiting["id"], "decision": "deny" })).await;
        assert_eq!(st, 200);
        let _ = tokio::time::timeout(Duration::from_secs(10), held).await.unwrap().unwrap();
        // The end, told to the session that asked for the run.
        let told = until_value("the run's end told to its asker", 30, || async {
            let all = stored_for(&b, ASKER);
            let n = all.len();
            (n > seen_on_laptop.len() && all[seen_on_laptop.len()..].iter().any(|t| !t.contains("] Started "))).then(|| json!(all[seen_on_laptop.len()..]))
        })
        .await;
        seen_on_laptop.extend(told.as_array().unwrap().iter().map(ToString::to_string));
        let text = told.to_string();
        if marked {
            assert!(!text.contains(S) && !text.contains("last words"), "the asker is told what a guest led it to say: {text}");
        } else {
            assert!(text.contains(S), "the control: the asker is told the last words: {text}");
        }
        // The next run starts in the same folder, which a guarded run refuses while the check
        // of this one is pending.
        end_runs(&c).await;
    }
    drop((a, b, c));
    let _ = std::fs::remove_dir_all(root);
}

fn ran_count(h: &Host) -> usize {
    fake_runs(h).len()
}
