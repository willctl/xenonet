//! The sessions XenoNet holds open over ACP (compose/acp.rs), with a fake
//! agent: this test binary, run again as `fake-agent`, which speaks as
//! much of ACP v1 as a session needs, a JSON message a line. It ends when a
//! file named `stop` appears in its folder. It opens earlier sessions when
//! `keeps` is there, and has none of them when `lost` is; each request it
//! got is a line of `asked`.
//!
//! A turn's last line says what it does: `ask` asks to run a command and
//! waits, and anything else ends the turn at once.
#![expect(clippy::unwrap_used, clippy::panic, reason = "test code with a main of its own, which clippy.toml's test allowances don't reach: a failing test says where")]

use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use xenonet_api::cores::Cores;
use xenonet_api::wire::WireEnv;
use xenonet_authz::Information;
use xenonet_service::compose::acp::AcpSide;
use xenonet_service::compose::runtime::acp::{Acp, Failed, Message, Start, Started};
use xenonet_service::compose::runtime::{asks, Runtime, Setup};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().is_some_and(|a| a == "fake-agent") {
        fake::run();
        return;
    }
    let filter: Vec<&String> = args.iter().filter(|a| !a.starts_with('-')).collect();
    let tests: &[(&str, fn())] = &[
        ("a_session_whose_agent_has_gone_is_let_go", a_session_whose_agent_has_gone_is_let_go),
        ("a_message_opens_a_closed_session_again", a_message_opens_a_closed_session_again),
        ("an_ask_whose_agent_has_gone_is_withdrawn", an_ask_whose_agent_has_gone_is_withdrawn),
        ("a_stopped_session_ends_mid_turn_and_is_not_opened_again", a_stopped_session_ends_mid_turn_and_is_not_opened_again),
        ("nothing_goes_over_acp_when_the_limits_cannot_be_read", nothing_goes_over_acp_when_the_limits_cannot_be_read),
        ("nothing_goes_over_acp_while_xenonet_is_paused", nothing_goes_over_acp_while_xenonet_is_paused),
    ];
    let mut failed = 0;
    for (name, test) in tests.iter().filter(|(n, _)| filter.is_empty() || filter.iter().any(|f| n.contains(f.as_str()))) {
        // What the engine runs on, as the service's own runtime is.
        let rt = tokio::runtime::Builder::new_multi_thread().enable_all().build().unwrap();
        let _in = rt.enter();
        let ok = std::panic::catch_unwind(test).is_ok();
        eprintln!("test {name} ... {}", if ok { "ok" } else { "FAILED" });
        failed += usize::from(!ok);
    }
    if failed > 0 {
        std::process::exit(1);
    }
}

/// A runtime of its own, with its files and the agent's folder in `dir`.
fn world(name: &str) -> (Arc<Runtime>, PathBuf) {
    let dir = std::env::temp_dir().join(format!("xenonet-acp-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let state = dir.join("state");
    let setup = Setup {
        demo: false,
        actors: false,
        port: 47997,
        home: dir.to_string_lossy().into_owned(),
        state_dir: state.to_string_lossy().into_owned(),
        projects_dir: dir.join("Projects").to_string_lossy().into_owned(),
        version: "0.0.0".into(),
        root: Path::new(env!("CARGO_MANIFEST_DIR")).ancestors().nth(2).unwrap().to_path_buf(),
        runs_bin: None,
        permission_hold_ms: None,
        launcher_exec: None,
        made_up: xenonet_service::compose::runtime::actors::MadeUp::none(),
        db: Some(Arc::new(xenonet_store::Db::open(&state).unwrap())),
    };
    xenonet_platforms::install();
    let w = xenonet_service::compose::runtime::runtime(&Cores::pending(false, false), setup, &WireEnv::new("0.0.0")).unwrap();
    (w, dir)
}

/// What whoever asked for a start hears of it, in order.
type Heard = Arc<Mutex<Vec<Value>>>;

/// A session of the fake agent in `dir`, its first turn `prompt`.
fn started(side: &AcpSide, w: &Arc<Runtime>, dir: &Path, prompt: &str) -> (String, Heard) {
    let (began, heard) = start(side, w, dir, prompt);
    (began.unwrap_or_else(|e| panic!("{e:?}")).session, heard)
}

fn start(side: &AcpSide, w: &Arc<Runtime>, dir: &Path, prompt: &str) -> (Result<Started, Failed>, Heard) {
    let heard = Heard::default();
    let h = heard.clone();
    let start = Start {
        app: "hermes-agent".into(),
        program: std::env::current_exe().unwrap().to_string_lossy().into_owned(),
        args: vec!["fake-agent".into()],
        cwd: dir.to_string_lossy().into_owned(),
        folder: "~".into(),
        by: json!({ "kind": "you", "id": "you", "title": "You" }),
        from: None,
        delegation: None,
        prompt: Information::new(prompt.to_string()),
        answer: Arc::new(move |_, _, body| h.lock().unwrap().push(body)),
    };
    (side.start(w, start), heard)
}

/// Waits five seconds at most for `ok`.
fn soon(what: &str, mut ok: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs(5);
    while !ok() {
        assert!(Instant::now() < end, "{what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn message(text: &str) -> Message<'_> {
    Message { id: "7", from: "Docs", verified: None, text, user: false }
}

/// An agent that ends between turns: its session isn't held any more, so a
/// message goes another way, and whoever asked hears that it closed.
fn a_session_whose_agent_has_gone_is_let_go() {
    let (w, dir) = world("gone");
    let side = AcpSide::new(Duration::from_mins(30));
    let (session, heard) = started(&side, &w, &dir, "hello");
    soon("its first turn ends", || side.holds(&session) && !heard.lock().unwrap().is_empty());
    assert_eq!(heard.lock().unwrap()[0]["live"], json!(true));
    std::fs::write(dir.join("stop"), "").unwrap();
    soon("it's no longer held", || !side.holds(&session));
    assert!(side.deliver(&session, message("are you there?")).is_err());
    soon("whoever asked hears it closed", || heard.lock().unwrap().last().unwrap()["closed"] == json!(true));
    let _ = std::fs::remove_dir_all(&dir);
}

/// A session closed for being idle, of an app XenoNet has no resume for:
/// the next message starts its agent again and is a turn of the same
/// session. One the agent no longer has is forgotten, and the message goes
/// another way.
fn a_message_opens_a_closed_session_again() {
    let (w, dir) = world("again");
    std::fs::write(dir.join("keeps"), "").unwrap();
    let side = AcpSide::new(Duration::from_millis(50));
    let (session, heard) = started(&side, &w, &dir, "hello");
    let closed = |times: usize| heard.lock().unwrap().iter().filter(|b| b["closed"] == json!(true)).count() == times;
    soon("it closes when idle", || closed(1) && side.holds(&session));
    side.deliver(&session, message("one more thing")).unwrap();
    soon("it closes again", || closed(2));
    let asked = std::fs::read_to_string(dir.join("asked")).unwrap();
    let asked: Vec<&str> = asked.lines().collect();
    assert_eq!(asked, ["initialize", "session/new", "session/prompt s1: hello", "initialize", "session/load s1", "session/prompt s1: one more thing"]);

    std::fs::write(dir.join("lost"), "").unwrap();
    soon("it's remembered", || side.holds(&session));
    let why = side.deliver(&session, message("and another")).unwrap_err();
    assert!(why.contains("no such session"), "{why}");
    assert!(!side.holds(&session));
    let _ = std::fs::remove_dir_all(&dir);
}

/// An agent that ends while its permission prompt waits for you: the
/// prompt leaves Needs you, since an Allow would reach nobody.
fn an_ask_whose_agent_has_gone_is_withdrawn() {
    let (w, dir) = world("ask");
    let side = AcpSide::new(Duration::from_mins(30));
    let (session, heard) = started(&side, &w, &dir, "ask");
    let waiting = || asks::list(&w)["asks"].as_array().unwrap().len();
    soon("the ask waits", || waiting() == 1);
    std::fs::write(dir.join("stop"), "").unwrap();
    soon("the ask is withdrawn", || waiting() == 0);
    soon("the turn has failed, with no session left", || {
        let heard = heard.lock().unwrap();
        heard.first().is_some_and(|b| b["outcome"] == json!("failed") && b["live"] == json!(false)) && heard.last().unwrap()["closed"] == json!(true)
    });
    assert!(!side.holds(&session));
    let _ = std::fs::remove_dir_all(&dir);
}

/// A session you stop in the middle of a turn: its agent goes, what it asked
/// of you with it, and no message opens it again, though its agent keeps
/// sessions. Another session goes on.
fn a_stopped_session_ends_mid_turn_and_is_not_opened_again() {
    let (w, dir) = world("stopped");
    std::fs::write(dir.join("keeps"), "").unwrap();
    let side = AcpSide::new(Duration::from_mins(30));
    let (session, heard) = started(&side, &w, &dir, "ask");
    let waiting = || asks::list(&w)["asks"].as_array().unwrap().len();
    soon("the ask waits", || waiting() == 1);
    assert_eq!(side.open(), [session.clone()]);
    assert!(!side.stop("hermes-agent:not-there") && side.stop(&session) && !side.stop(&session));
    soon("the ask is withdrawn", || waiting() == 0);
    soon("whoever asked hears it was stopped", || heard.lock().unwrap().iter().any(|b| b["limit"] == json!("stopped") && b["live"] == json!(false)));
    assert!(side.open().is_empty() && !side.holds(&session));
    assert!(side.deliver(&session, message("go on")).is_err());
    let asked = std::fs::read_to_string(dir.join("asked")).unwrap();
    assert!(!asked.contains("session/load"), "{asked}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// With limits that can't be read, a session is neither started nor given
/// another turn.
fn nothing_goes_over_acp_when_the_limits_cannot_be_read() {
    let (w, dir) = world("unread");
    let side = AcpSide::new(Duration::from_mins(30));
    let (session, _) = started(&side, &w, &dir, "hello");
    soon("its first turn ends", || side.holds(&session));
    let db = w.setup.db.clone().unwrap();
    db.set_setting(xenonet_engine::delivery::limits::SETTING, Some(&json!({ "minutes": 0 }))).unwrap();
    let why = side.deliver(&session, message("go on")).unwrap_err();
    assert!(why.contains("can't be read"), "{why}");
    assert!(side.holds(&session), "it waits for limits that can");
    db.set_setting(xenonet_engine::delivery::limits::SETTING, None).unwrap();
    side.deliver(&session, message("go on now")).unwrap();
    let _ = std::fs::remove_dir_all(&dir);
}

/// Everything stopped while a session is being opened: the pause comes first,
/// so the session is seen among the open ones or it sees the pause, and none
/// is left running behind the stop. One that was closed isn't opened either,
/// and is there for a message once you resume.
fn nothing_goes_over_acp_while_xenonet_is_paused() {
    let (w, dir) = world("paused");
    std::fs::write(dir.join("keeps"), "").unwrap();
    let pause = |on: bool| w.policy.with(|p, h| p.set_paused(h, on, "you")).map(|_| ()).unwrap_or_else(|_| panic!("the pause is kept"));
    let side = AcpSide::new(Duration::from_millis(50));
    let (session, heard) = started(&side, &w, &dir, "hello");
    soon("it closes when idle", || heard.lock().unwrap().iter().any(|b| b["closed"] == json!(true)) && side.holds(&session));
    let asked = || std::fs::read_to_string(dir.join("asked")).unwrap();
    pause(true);
    let before = asked();
    let why = side.deliver(&session, message("go on")).unwrap_err();
    assert!(why.contains("paused"), "{why}");
    assert_eq!(asked(), before, "its agent wasn't started for it");
    let (began, heard) = start(&side, &w, &dir, "hello again");
    assert!(matches!(began, Err(Failed::Unproven(why)) if why.contains("paused")));
    assert!(side.open().is_empty() && heard.lock().unwrap().is_empty());
    assert!(!asked().contains("hello again"), "its prompt never went");
    pause(false);
    side.deliver(&session, message("go on now")).unwrap();
    let _ = std::fs::remove_dir_all(&dir);
}

mod fake {
    use serde_json::{json, Value};
    use std::io::{BufRead as _, Write as _};
    use std::path::Path;
    use std::time::Duration;

    fn send(m: &Value) {
        let mut out = std::io::stdout().lock();
        writeln!(out, "{m}").unwrap();
        out.flush().unwrap();
    }

    pub fn run() {
        std::thread::spawn(|| loop {
            if Path::new("stop").exists() {
                std::process::exit(3);
            }
            std::thread::sleep(Duration::from_millis(20));
        });
        for line in std::io::stdin().lock().lines() {
            let m: Value = serde_json::from_str(&line.unwrap()).unwrap();
            let said = m["params"]["prompt"][0]["text"].as_str().and_then(|t| t.lines().last()).unwrap_or("");
            if let Some(method) = m["method"].as_str() {
                let session = m["params"]["sessionId"].as_str().map(|s| format!(" {s}")).unwrap_or_default();
                let said = if said.is_empty() { String::new() } else { format!(": {said}") };
                let mut asked = std::fs::OpenOptions::new().create(true).append(true).open("asked").unwrap();
                writeln!(asked, "{method}{session}{said}").unwrap();
            }
            let result = match m["method"].as_str() {
                Some("initialize") => json!({ "protocolVersion": 1, "agentCapabilities": { "loadSession": Path::new("keeps").exists() } }),
                // As Hermes answers for a session it doesn't have.
                Some("session/load") if Path::new("lost").exists() => json!({}),
                Some("session/load") => json!({ "modes": { "currentModeId": "default", "availableModes": [{ "id": "default", "name": "Default" }] } }),
                Some("session/new") => json!({ "sessionId": "s1" }),
                Some("session/prompt") => {
                    if said == "ask" {
                        let call = json!({ "toolCallId": "t1", "title": "run ls", "kind": "execute", "rawInput": { "command": "ls" } });
                        let options = json!([{ "optionId": "once", "name": "Once", "kind": "allow_once" }]);
                        send(
                            &json!({ "jsonrpc": "2.0", "id": "a1", "method": "session/request_permission", "params": { "sessionId": "s1", "toolCall": call, "options": options } }),
                        );
                        continue;
                    }
                    json!({ "stopReason": "end_turn" })
                }
                _ => continue,
            };
            send(&json!({ "jsonrpc": "2.0", "id": m["id"], "result": result }));
        }
    }
}
