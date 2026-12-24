//! A start in a cell: the person's own `confine: cell` start of Claude Code
//! or Codex on this machine (docs/design/confinement.md, "A run in a cell").
//!
//! The run is one turn in a clone of the prepared cell. What it keeps here
//! is a record of its own, not a session Claude Code wrote: under XenoNet's
//! state folder (`cells/runs/<id>/`), in no folder XenoNet tails or Claude
//! Code reads, holding the prompt, the state, the last message, the denials
//! and the files added, changed and removed against what was staged, with
//! the cell's stream-json output beside it (capped) and the manifest. The
//! store marks the run "confined: cell" before it begins, so it is never
//! resumed, copied, woken or messaged (`sandbox::refuse_cell`).

use crate::cells::check::Standing;
use crate::cells::claude::ClaudeRun;
use crate::cells::codex::CodexRun;
use crate::cells::secret::RunSecret;
use crate::cells::shared::Outcome;
use crate::cells::CellRunner;
use crate::compose::runtime::chatgpt::{self, Kept, KeptSession, SessionLock};
use crate::compose::runtime::starts::Answer;
use crate::compose::runtime::Runtime;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use xenonet_engine::confine::{plan, wall_for_identity, CellRequest, ConfineError};
use xenonet_engine::delivery::limits::{self, Ended};
use xenonet_engine::delivery::starts;
use xenonet_text::time::now_ms;

/// The most of a run's stream-json output that is kept: 1 MiB, cut at a
/// line, with the record saying so.
pub const OUTPUT_CAP: usize = 1 << 20;

/// The variable that has Claude Code end its turn after so many answers
/// (2.1.357 reads it, and doesn't start with one that isn't a number). The
/// cell's wrapper starts Claude Code with fixed arguments, made when the cell
/// was prepared, so the limit comes this way and not as `--max-turns`.
const CLAUDE_STEPS: &str = "CLAUDE_CODE_MAX_TURNS";

/// Why a start in a cell is only the person's own, at their own console, on
/// this machine.
pub const NOT_HERE: &str =
    "a start in a cell is for your own console's starts on this machine: an intent's run, a delegated start and one asked for from another machine don't run in a cell";

/// What the person is told when a run begins. The cell itself reaches the
/// public internet (the app needs its API); only what the app runs in its
/// own sandbox is held to the run's domains, and the cell can't reach this
/// machine or private addresses.
const WORDS: &str = "It runs once, in a sealed cell that can reach the internet but not this machine or private addresses. Claude Code's own sandbox is inside it: the commands it runs there reach no network beyond the domains you allowed (none). What it changes comes back for you to look at; nothing reaches your folder until you apply it.";

/// The same for Codex, whose sandbox is different: its commands have no
/// network at all (it takes no list of domains), they can read the whole cell
/// and not only your folder (the cell holds nothing of yours), and the run
/// signs in with an OpenAI API key, which bills.
const CODEX_WORDS: &str = "It runs once, in a sealed cell that can reach the internet but not this machine or private addresses. Codex's own sandbox is inside it: the commands it runs there have no network, and can read the whole cell, which holds nothing of yours, but write only in your folder's copy. It signs in with your OpenAI API key, and a run bills it. What it changes comes back for you to look at; nothing reaches your folder until you apply it.";

/// The same when Codex signs in with your ChatGPT subscription: no API cost,
/// the plan's usage limits, shared with your own Codex on this machine.
const CODEX_CHATGPT_WORDS: &str = "It runs once, in a sealed cell that can reach the internet but not this machine or private addresses. Codex's own sandbox is inside it: the commands it runs there have no network, and can read the whole cell, which holds nothing of yours (the ChatGPT sign-in is kept out of their reach), but write only in your folder's copy. It signs in with your ChatGPT subscription through a sign-in of its own, not your Codex's here, and a run counts against your plan's usage limits, which your Codex on this machine shares. What it changes comes back for you to look at; nothing reaches your folder until you apply it.";

/// What the person is told when a run of `app` begins.
fn words(app: &str, chatgpt: bool) -> &'static str {
    match (app, chatgpt) {
        ("codex", true) => CODEX_CHATGPT_WORDS,
        ("codex", false) => CODEX_WORDS,
        _ => WORDS,
    }
}

/// What the run itself is told holds it. Not `words`, which speak to the
/// person: a run is not told of a bill, nor that the cell beside its commands
/// reaches the internet.
const HOLDS: &str = "It runs in a cell of its own, on a copy of the project: its commands write only in the current folder and reach no network.";

/// Where the records are.
pub fn dir(w: &Runtime) -> PathBuf {
    Path::new(&w.setup.state_dir).join("cells").join("runs")
}

/// The runner for starts in a cell: the one a test gave, else one on
/// Adytum's folder and Lima.
pub(crate) fn runner(w: &Runtime) -> Result<Arc<CellRunner>, String> {
    if let Some(r) = w.starts.cells_runner() {
        return Ok(r);
    }
    if cfg!(windows) {
        return Err("a start in a cell isn't available on Windows: Adytum makes its cells with Lima, which runs on macOS and Linux".into());
    }
    let home = adytum::home().ok_or("Adytum's folder can't be found, so a start in a cell has nowhere to keep its cells")?;
    let made = Arc::new(CellRunner::lima(home, CellRunner::apps()).map_err(|e| e.to_string())?);
    w.starts.set_cells(made.clone());
    Ok(made)
}

/// The person's wall, for what runs in a cell for them.
pub(crate) fn wall_of(w: &Runtime) -> Result<adytum::Wall, String> {
    let Some(g) = crate::compose::runtime::ground::ground(w, None) else { return Err("this machine's governance isn't plugged in".into()) };
    let person =
        g.facts.identity.person_id().and_then(|p| xenonet_authz::PersonId::new(&p).ok()).ok_or("this machine has no identity of yours yet, and your cells are behind your wall")?;
    wall_for_identity(&person).map_err(|e| e.to_string())
}

/// `xenonet cells`: the person's wall and the cell prepared behind it, which
/// is how the command knows what to prepare.
pub fn status(w: &Runtime) -> Result<Value, String> {
    let Some(g) = crate::compose::runtime::ground::ground(w, None) else { return Err("this machine's governance isn't plugged in".into()) };
    let person =
        g.facts.identity.person_id().and_then(|p| xenonet_authz::PersonId::new(&p).ok()).ok_or("this machine has no identity of yours yet, and your cells are behind your wall")?;
    let wall = wall_for_identity(&person).map_err(|e| e.to_string())?;
    if cfg!(windows) {
        return Ok(json!({ "wall": wall.as_str(), "supported": false, "prepared": null }));
    }
    let runner = runner(w)?;
    let prepared = runner.prepared(&wall).map_err(|e| e.to_string())?;
    let check = prepared.as_ref().map(|p| check_json(&runner.standing(&wall, p)));
    Ok(json!({ "wall": wall.as_str(), "supported": true, "prepared": prepared, "check": check }))
}

/// What is known of a cell's wall, for the command that shows it.
fn check_json(standing: &Standing) -> Value {
    let mut v = json!({ "standing": standing.word() });
    if let Standing::Checked { record, changed } = standing {
        v["at"] = json!(record.at);
        v["changed"] = json!(changed);
        v["points"] = json!(record.points);
    }
    v
}

/// Starts the run in a cell and returns at once, with the run's id; the end
/// is told through `answer` as any start's is.
pub fn start(w: &Runtime, by: &Value, cwd: &str, prompt: &str, app: &str, answer: Answer) -> Result<Value, String> {
    if !matches!(app, "claude" | "codex") {
        return Err(format!("only Claude Code and Codex run in a cell yet, and {app} was asked for"));
    }
    // What it is held to from its start, or no start.
    let limits = crate::compose::runtime::bounds::limits(w)?;
    let runner = runner(w)?;
    sweep(w);
    let Some(g) = crate::compose::runtime::ground::ground(w, None) else { return Err("this machine's governance isn't plugged in, so it starts nothing".into()) };
    let person =
        g.facts.identity.person_id().and_then(|p| xenonet_authz::PersonId::new(&p).ok()).ok_or("this machine has no identity of yours yet, and a cell run is behind your wall")?;
    let wall = wall_for_identity(&person).map_err(|e| e.to_string())?;
    // Refused here, in words, before anything is made: the same two
    // refusals the runner would make.
    let Some(prepared) = runner.prepared(&wall).map_err(|e| e.to_string())? else {
        return Err(ConfineError::NotPrepared { wall: wall.to_string() }.to_string());
    };
    if let Some(why) = prepared.stale(app) {
        return Err(why);
    }
    // The wall's last check: found open, nothing begins from this cell, and
    // otherwise what is known of it goes with the run.
    let standing = runner.standing(&wall, &prepared);
    if let Some(why) = standing.refusal(app) {
        return Err(why);
    }
    // The app's own sign-in: Claude Code's runs token, or Codex's API key or ChatGPT session.
    let no_sign_in = || crate::cells::secret::no_sign_in(app).to_string();
    let (token, handed, held): (RunSecret, Option<KeptSession>, Option<SessionLock>) = if app == "codex" {
        let kept = crate::compose::runtime::starts::codex_run_sign_in(w)?;
        match kept {
            Some(Kept::Key(k)) => (RunSecret::new(k), None, None),
            Some(Kept::Session(_)) => {
                // One user of a sign-in at a time, across every XenoNet of the person: two refreshing one token
                // would sign it out. The lock is taken first and the session read again under it, so a sign-in
                // that ended while this waited is the one the run is handed.
                let held = SessionLock::take_at(&w.starts.codex_lock_path()?).ok_or(chatgpt::BUSY)?;
                match crate::compose::runtime::starts::codex_run_sign_in(w)? {
                    Some(Kept::Session(k)) => (RunSecret::holding(k.json.clone(), xenonet_codex::signin::tokens_of(&k.json)), Some(k), Some(held)),
                    _ => return Err(no_sign_in()),
                }
            }
            None => return Err(no_sign_in()),
        }
    } else {
        (crate::compose::runtime::starts::run_token(w).map(RunSecret::new).ok_or_else(no_sign_in)?, None, None)
    };
    if !token.is_one_line() {
        return Err(no_sign_in());
    }
    let protected = [adytum::home().unwrap_or_default(), PathBuf::from(&w.setup.state_dir)];
    // The run is told its scope, as a vendor run is; the record keeps the
    // person's own words.
    let told = format!("{}\n\n{prompt}", starts::scope(HOLDS));
    let mut planned = plan(
        &*runner,
        &CellRequest {
            wall: wall.as_str(),
            signer_id: &person,
            app,
            args: &[],
            stdin: Some(told.as_bytes()),
            project: Path::new(cwd),
            protected: &protected,
            offered_env: &[],
            host_home: &w.setup.home,
            copy_out: true,
            keep: false,
            deadline: Some(Duration::from_secs_f64(limits.ms() / 1000.0)),
        },
    )
    .map_err(|e| e.to_string())?;
    if app == "claude" {
        planned.env.push((CLAUDE_STEPS.to_owned(), limits.steps.to_string()));
    }
    let world = w.arc().ok_or("this XenoNet can't run a start in the background")?;
    let id = format!("cell_{}", crate::compose::runtime::starts::uuid()?);
    let cell = runner.new_name().map_err(|e| e.to_string())?;
    // No mark, no record, no run.
    // Marked by the id it has on the map too, so it is refused under either.
    crate::compose::runtime::sandbox::mark_cell(w, &id)?;
    crate::compose::runtime::sandbox::mark_cell(w, &format!("{app}:{id}"))?;
    let folder = xenonet_os::paths::tilde(cwd, &w.setup.home);
    let now = now_ms();
    // The folder as the plan resolved it, with its device and inode, so what the
    // run brings back is only ever taken in to that same folder. The cell's name is
    // there before the cell is, so the next XenoNet can remove one this left behind.
    let record = json!({
        "id": id, "app": app, "confined": "cell", "folder": cwd, "prompt": prompt, "state": "running", "at": now, "by": by,
        "project": planned.project.to_string_lossy(), "projectId": planned.project_id.map(|(dev, ino)| json!([dev, ino])),
        "cell": cell.as_str(), "chatgpt": handed.is_some(), "wallCheck": standing.word(), "limits": limits.json(),
    });
    let file = dir(w).join(&id);
    // Held before there is a record to find, and until the record has its end.
    let owned = own(&file).ok_or("the run's folder couldn't be locked, and a cell run that nobody would clean up after isn't started")?;
    save(&file, "record.json", &record).map_err(|e| format!("the run's record couldn't be kept ({e}), and a cell run that can't be recorded isn't started"))?;
    // Everything was stopped while this was being made ready: stopping pauses
    // XenoNet first and then looks for the records, so it saw this one, or
    // this sees the pause.
    if w.policy.with(|p, _| p.paused()) {
        runner.stop(cell.as_str(), Ended::StoppedAll);
    }
    let (run_id, run_folder, run_app) = (id.clone(), folder.clone(), app.to_owned());
    nudge(w);
    let chatgpt_mode = handed.is_some();
    let overridden = w.starts.codex_key_overridden();
    std::thread::spawn(move || {
        let _held = held;
        let _owned = owned;
        let mut back = None;
        let ran = if run_app == "codex" {
            let run = if chatgpt_mode { CodexRun::session(&planned, &token) } else { CodexRun::key(&planned, &token) };
            let ran = runner.run_codex(&run, &cell);
            back = run.session_back();
            ran
        } else {
            runner.run_claude(&ClaudeRun { plan: &planned, token: &token, domains: &[] }, &cell)
        };
        // What Codex refreshed of the session, before anything is told: kept if nobody
        // replaced the sign-in meanwhile, and a copy that is dropped is revoked.
        if let Some(handed) = &handed {
            let store = crate::compose::runtime::starts::secrets(&world);
            let revoke = |json: &str| crate::cells::revoke::revoke_session(json).is_ok();
            let said = if overridden {
                "a test's session is not kept".to_owned()
            } else {
                chatgpt::settle(&store, starts::sign_in_target("codex").unwrap_or_default(), handed, back, &revoke)
            };
            world.log("info", "cells.chatgpt", &said);
        }
        let ended = runner.settle_stop(cell.as_str());
        end(&world, &file, record, ended, &run_id, &run_folder, &run_app, chatgpt_mode, ran, &answer);
    });
    Ok(
        json!({ "session": id, "agent": null, "pid": null, "folder": folder, "app": app, "cell": true, "sandbox": { "domains": [], "words": format!("{} {}", words(app, chatgpt_mode), standing.words(app)) } }),
    )
}

/// The runs in a cell under way, by their records.
pub fn running(w: &Runtime) -> Vec<Value> {
    let read = |run: PathBuf| std::fs::read_to_string(run.join("record.json")).ok().and_then(|t| serde_json::from_str::<Value>(&t).ok());
    let all = std::fs::read_dir(dir(w)).into_iter().flatten().flatten().filter_map(|e| read(e.path()));
    all.filter(|r| r["state"] == "running" && r["id"].is_string()).collect()
}

/// Asks the run `id` to stop: false when none by that id is under way. What it
/// had changed is still brought back for the person to look at.
pub fn stop(w: &Runtime, id: &str, why: Ended) -> Result<bool, String> {
    let Some(run) = running(w).into_iter().find(|r| r["id"] == id) else { return Ok(false) };
    let cell = run["cell"].as_str().ok_or_else(|| format!("{id}'s record doesn't name its cell"))?;
    runner(w)?.stop(cell, why);
    Ok(true)
}

/// The lock on a run's folder that the XenoNet running it holds, or None
/// while another does. The system frees it when that process ends, however
/// it does, so a run still marked running whose lock is free has nobody left
/// to end it. (Not the lock an apply or a discard takes, on the folder
/// itself: a discard is to say that the run is running, not wait for it.)
fn own(run: &Path) -> Option<std::fs::File> {
    std::fs::create_dir_all(run).ok()?;
    let file = std::fs::OpenOptions::new().create(true).truncate(false).write(true).open(run.join("running.lock")).ok()?;
    file.try_lock().ok().map(|()| file)
}

/// At start, on a thread of its own: ends the runs a XenoNet that is gone
/// left marked running. Each one's cell and staged copy are removed, by the
/// name in its record and no other, since other XenoNets keep their cells in
/// the same Adytum folder. The runs past their days go after that and not
/// before, since a record is what names a cell.
pub fn resume(w: &Runtime) {
    if w.setup.demo {
        return;
    }
    let Some(w) = w.arc() else { return };
    std::thread::spawn(move || {
        let mut settled = false;
        for run in std::fs::read_dir(dir(&w)).into_iter().flatten().flatten().map(|e| e.path()) {
            let read = || std::fs::read_to_string(run.join("record.json")).ok().and_then(|t| serde_json::from_str::<Value>(&t).ok()).filter(|r| r["state"] == "running");
            if read().is_none() {
                continue;
            }
            // Read again once it is held: the run may have ended meanwhile.
            let Some(_owned) = own(&run) else { continue };
            let Some(record) = read() else { continue };
            if !std::mem::replace(&mut settled, true) {
                if let Err(why) = runner(&w).and_then(|r| r.reconcile_now().map_err(|e| e.to_string())) {
                    w.log("warn", "cells.resume", &format!("Adytum's ledger couldn't be settled: {why}"));
                }
            }
            cut_short(&w, &run, record);
        }
        sweep(&w);
    });
}

/// Ends the record of a run whose XenoNet is gone, once its cell is removed.
fn cut_short(w: &Runtime, run: &Path, mut record: Value) {
    let mut why = "XenoNet stopped while this ran, so it was cut short: nothing it did reached your folder, and what it had changed is gone.".to_owned();
    if let Some(cell) = record["cell"].as_str() {
        if let Err(e) = runner(w).and_then(|r| r.remove_left(cell).map_err(|e| e.to_string())) {
            let left = format!(" Its cell {cell} couldn't be removed ({e}): remove it with `adytum rm {cell}`.");
            why.push_str(&left);
        }
    }
    if record["chatgpt"] == true {
        why.push_str(
            " Codex may have renewed your ChatGPT sign-in in the cell, which went with it: if the next run is refused, sign in again with xenonet runs sign-in --app codex.",
        );
    }
    let id = record["id"].as_str().unwrap_or_default().to_owned();
    w.log("warn", "start.cell", &format!("{id}: {why}"));
    record["state"] = json!("failed");
    record["reason"] = json!(why);
    record["ended"] = json!(now_ms());
    if let Err(e) = save(run, "record.json", &record) {
        w.log("warn", "start.cell", &format!("{id}'s record couldn't be kept: {e}"));
    }
    nudge(w);
}

/// Runs older than this are removed, record and result.
pub const KEEP_DAYS: f64 = 7.0;

/// How a run's result folder is removed: only one the runner made under its
/// staging folder (or, in the demo, under its own).
#[cfg(unix)]
fn remover(w: &Runtime) -> impl Fn(&Path) -> Result<(), String> {
    let stage = w.starts.cells_runner().map(|r| r.stage_root()).or_else(|| adytum::home().map(|h| h.join("xn-stage")));
    let demo = w.setup.demo.then(|| Path::new(&w.setup.state_dir).join("cells").join("results"));
    move |result: &Path| {
        if let Some(root) = &demo {
            let (root, run) = (std::fs::canonicalize(root).map_err(|e| e.to_string())?, result.parent().and_then(|p| std::fs::canonicalize(p).ok()));
            return match run.filter(|r| r.parent() == Some(root.as_path())) {
                Some(run) => std::fs::remove_dir_all(run).map_err(|e| e.to_string()),
                None => Err(format!("{} is not a result this demo made", result.display())),
            };
        }
        let stage = stage.as_ref().ok_or("Adytum's folder can't be found, so a result can't be removed")?;
        crate::cells::remove_result_under(stage, result).map_err(|e| e.to_string())
    }
}

/// Removes the runs more than [`KEEP_DAYS`] old, record and result. Called
/// when a run starts, when they are listed and when the service starts
/// (`resume`).
pub fn sweep(w: &Runtime) -> Vec<String> {
    #[cfg(unix)]
    {
        let gone = crate::cells::review::sweep(&dir(w), now_ms(), KEEP_DAYS * 86_400e3, &remover(w));
        if !gone.is_empty() {
            w.log("info", "cells.sweep", &format!("{} cell run(s) older than {KEEP_DAYS} days removed: {}", gone.len(), gone.join(", ")));
            nudge(w);
        }
        gone
    }
    #[cfg(not(unix))]
    {
        let _ = w;
        Vec::new()
    }
}

/// What the API does with a run in a cell: `list`, `diff`, `apply` or
/// `discard` (the person's own, by the routes' rules).
pub fn api(w: &Runtime, action: &str, id: &str, body: &Value) -> Result<Value, String> {
    #[cfg(not(unix))]
    {
        let _ = (w, action, id, body);
        Err("a start in a cell isn't available on Windows".into())
    }
    #[cfg(unix)]
    {
        use crate::cells::review;
        let runs = dir(w);
        match action {
            "list" => {
                sweep(w);
                let mut list = review::list(&runs);
                for r in &mut list {
                    // Whether the output is still what was written, by the hash its record has.
                    if let Some(id) = r["id"].as_str().filter(|_| r["output"].is_object()) {
                        r["kept"] = json!(crate::evidence::check(&runs.join(id).join("output.jsonl"), &r["output"]));
                    }
                    r["signs"] = Value::Array(xenonet_sources::refusals::signs::shown(&r["signs"]));
                }
                Ok(json!({ "runs": list }))
            }
            "diff" => {
                let run = review::open(&runs, id)?;
                let listing = review::diff_listing(&run)?;
                // The digest names exactly this listing: an apply carries it back as `seen`.
                Ok(json!({ "id": id, "files": listing.files, "more": listing.more, "digest": listing.digest, "result": run.result.to_string_lossy() }))
            }
            "apply" => {
                let run = review::open(&runs, id)?;
                let with_hidden = match &body["withHidden"] {
                    Value::Null | Value::Bool(false) => None,
                    Value::Array(names) => Some(names.iter().map(|n| n.as_str().map(str::to_owned).ok_or("withHidden is a list of file names")).collect::<Result<Vec<_>, _>>()?),
                    _ => return Err("withHidden is the list of files the diff marks hidden, by name: a yes alone is not taken".into()),
                };
                let seen = match &body["seen"] {
                    Value::Null => None,
                    Value::String(digest) => Some(digest.clone()),
                    _ => return Err("seen is the digest the diff printed".into()),
                };
                let opts = review::Options { leave_held_out: body["leaveHeldOut"].as_bool().unwrap_or(false), with_hidden, seen };
                // The record is written while the run's folder is still locked, so a second
                // apply can't begin between the files and the note of them.
                let note = |said: &review::Applied| -> Result<(), String> {
                    let mut record = run.record.clone();
                    if said.done {
                        record["applied"] = json!({ "at": now_ms(), "wrote": said.wrote, "removed": said.removed, "left": said.refused, "leftover": said.leftover });
                    } else if !said.partial.is_empty() {
                        // Part of a failed apply could not be put back: the record says which files, and where each original is.
                        record["partial"] = json!({ "at": now_ms(), "wrote": said.wrote, "removed": said.removed, "notPutBack": said.partial });
                    } else {
                        return Ok(());
                    }
                    save(&run.dir, "record.json", &record).map_err(|e| format!("it was applied, but the record couldn't be updated: {e}"))?;
                    nudge(w);
                    Ok(())
                };
                let said = review::apply_with(&run, opts, &note)?;
                let mut said = json!(said);
                said["result"] = json!(run.result.to_string_lossy());
                Ok(said)
            }
            "discard" => {
                review::discard(&runs, id, &remover(w))?;
                nudge(w);
                Ok(json!({ "ok": true, "id": id }))
            }
            _ => Err(format!("no such action: {action}")),
        }
    }
}

/// Asks the map to be made again now, since a run's record changed: the
/// folder's watch says so too, but a system's file events can come tens of
/// seconds late, and the person is looking at the node.
fn nudge(w: &Runtime) {
    if let Some(w) = w.arc() {
        std::thread::spawn(move || {
            let _ = w.block_on(w.map.state.refresh_after_change());
        });
    }
}

/// Writes one of a run's files, private to the person.
fn save(dir: &Path, name: &str, value: &Value) -> std::io::Result<()> {
    let text = format!("{}\n", serde_json::to_string_pretty(value).unwrap_or_default());
    let part = dir.join(format!("{name}.part"));
    crate::compose::runtime::sandbox::write_private(&part, &text).and_then(|()| std::fs::rename(&part, dir.join(name)))
}

/// The end of a run of `app`: its record and files kept, then told.
#[expect(clippy::too_many_arguments, reason = "the end's parts")]
fn end(w: &Runtime, dir: &Path, mut record: Value, stopped: Option<Ended>, id: &str, folder: &str, app: &str, chatgpt: bool, ran: Result<Outcome, ConfineError>, answer: &Answer) {
    let minutes = ((now_ms() - record["at"].as_f64().unwrap_or(0.0)) / 60e3).round();
    let mut body = json!({ "session": id, "minutes": minutes, "app": app, "live": false, "cell": true, "folder": folder });
    record["ended"] = json!(now_ms());
    let limits = limits::read(&record["limits"]).unwrap_or_default();
    let mut limit = stopped;
    match ran {
        Ok(out) => {
            // Read whole, since how it ended comes last; only what is kept
            // of it is cut.
            let printed = String::from_utf8_lossy(&out.stdout);
            let finish = starts::finish(app, &printed);
            // Codex says it has no sign-in at all on standard error alone.
            let signed_out = starts::cell_signed_out(app, &printed) || (app == "codex" && starts::cell_signed_out(app, &out.stderr));
            let named = starts::session_of(app, &printed);
            let (text, capped) = capped(&out.stdout);
            // Read from all of it, so a run can't push what it did past
            // what is kept; the hash is of what is kept, to tell later that
            // it is still what was written.
            let project = record["project"].as_str().unwrap_or(folder).to_owned();
            let signs = signs_of(&project, &printed);
            record["signs"] = signs.kept();
            record["unread"] = json!(signs.unread());
            record["output"] = crate::evidence::note_of(text.as_bytes());
            // The session Claude Code named in the cell is marked too, so
            // it is not taken up by its own id either. The mark is made here,
            // at the end, because the id is the guest's to name: a run that
            // can't be marked says so in its outcome.
            let known: Vec<String> =
                w.map.sessions().ok().and_then(|v| v.as_array().cloned()).unwrap_or_default().iter().filter_map(|s| s["id"].as_str().map(str::to_owned)).collect();
            let marked = mark_named(named.as_deref(), app, |sid| known.iter().any(|k| k == sid), |sid| crate::compose::runtime::sandbox::mark_cell(w, sid));
            // Claude Code's sign-in is told to the person as a need (a sign-in
            // to give); Codex's key is its own, so its refusal is said here.
            let mut said =
                crate::compose::runtime::starts::end_body(w, app, Some(&id.to_string()), finish.as_ref(), out.stderr.trim(), false, signed_out && app != "codex", minutes, false);
            if signed_out && app == "codex" {
                said["outcome"] = json!("failed");
                said["reason"] = json!(if chatgpt {
                    "ChatGPT no longer accepts the sign-in Codex's runs in a cell use (it expired, was used by another copy or was revoked): run xenonet runs sign-in --app codex to sign in again"
                } else {
                    "OpenAI refused the API key Codex runs in a cell sign in with, or there was none: make a key at platform.openai.com and run xenonet runs sign-in --app codex"
                });
            }
            match &marked {
                Err(why) => {
                    w.log("warn", "start.cell", why);
                    said["outcome"] = json!("failed");
                    said["reason"] = json!(why);
                    record["unmarked"] = json!(why);
                }
                Ok(Some(why)) => record["unmarked"] = json!(why),
                Ok(None) => {}
            }
            // What ended it, from this side of the wall for time and a stop, and
            // by the app's own word for its steps.
            let steps = || out.status != Some(0) && starts::reached_steps(app, &printed);
            limit = limit.or(out.timed_out.then_some(Ended::Time)).or_else(|| steps().then_some(Ended::Steps));
            if let (Some(why), true) = (limit, marked.is_ok()) {
                crate::compose::runtime::bounds::tell(&mut said, why, limits);
            } else if marked.is_ok() && finish.is_none() && !signed_out && out.status != Some(0) {
                said["outcome"] = json!("failed");
                said["reason"] = json!(format!("{} exited with {:?} in the cell", if app == "codex" { "Codex" } else { "Claude Code" }, out.status));
            }
            let _ = save(dir, "manifest.json", &json!(out.manifest));
            let _ = crate::compose::runtime::sandbox::write_private(&dir.join("output.jsonl"), &text);
            let changes = json!(out.changes);
            record["state"] = json!("finished");
            record["outcome"] = said["outcome"].clone();
            for k in ["last", "denied", "reason"] {
                if !said[k].is_null() {
                    record[k] = said[k].clone();
                }
            }
            record["changes"] = changes.clone();
            record["result"] = json!(out.result.to_string_lossy());
            record["cell"] = json!(out.cell);
            record["status"] = json!(out.status);
            record["timedOut"] = json!(out.timed_out);
            record["outputCapped"] = json!(capped);
            record["session"] = json!(named);
            body = said;
            body["cell"] = json!(true);
            body["changes"] = changes;
            body["folder"] = json!(folder);
        }
        Err(e) => {
            let why = e.to_string();
            record["state"] = json!("failed");
            record["reason"] = json!(why);
            body["outcome"] = json!("failed");
            body["reason"] = json!(why);
        }
    }
    record["limit"] = json!(limit.map(Ended::as_str));
    if let Err(e) = save(dir, "record.json", &record) {
        w.log("warn", "start.cell", &format!("{id}'s record couldn't be kept: {e}"));
    }
    nudge(w);
    answer(w, "ended", body);
}

/// The signs in all that a run in a cell printed (evidence.rs), by the
/// paths of the cell: the copy of `project` and the cell's own home.
fn signs_of(project: &str, printed: &str) -> xenonet_sources::refusals::signs::Signs {
    let name = Path::new(project).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let guest = format!("{}/{name}", crate::cells::GUEST_IN);
    xenonet_sources::refusals::signs::Signs::read(crate::evidence::bounds(vec![guest], xenonet_engine::confine::CELL_HOME), printed)
}

/// Whether `text` is a UUID: 8-4-4-4-12 hex digits.
fn is_uuid(text: &str) -> bool {
    let parts: Vec<&str> = text.split('-').collect();
    parts.len() == 5 && parts.iter().zip([8, 4, 4, 4, 12]).all(|(p, n)| p.len() == n && p.chars().all(|c| c.is_ascii_hexdigit()))
}

/// Marks the session the app named in the cell, when it is one that can be
/// marked: the app's own session id (`<app>:` and a UUID) that no session
/// of this machine has already, since a name the guest made up must not
/// block a real session here. `Ok(None)` is marked or none was named,
/// `Ok(Some(why))` is a name left unmarked and why, and an error is a mark
/// the store would not keep, in words that say the session must not be
/// resumed.
fn mark_named(named: Option<&str>, app: &str, known: impl Fn(&str) -> bool, mark: impl FnOnce(&str) -> Result<(), String>) -> Result<Option<String>, String> {
    let Some(named) = named else { return Ok(None) };
    if !named.strip_prefix(&format!("{app}:")).is_some_and(is_uuid) {
        return Ok(Some(format!("the cell named a session id that isn't a session id of {app}, so it isn't one XenoNet could resume, and it was not marked")));
    }
    if known(named) {
        return Ok(Some("the cell named the id of a session this machine already has, so that session was left as it is, and it was not marked".into()));
    }
    mark(named).map(|()| None).map_err(|e| {
        format!("the session the cell named ({named}) isn't marked as a cell run ({e}), so it must not be resumed, copied, woken or messaged here; what the run changed is kept")
    })
}

/// The run's output as text, cut to [`OUTPUT_CAP`] at a line, and whether
/// it was cut.
fn capped(bytes: &[u8]) -> (String, bool) {
    if bytes.len() <= OUTPUT_CAP {
        return (String::from_utf8_lossy(bytes).into_owned(), false);
    }
    let cut = &bytes[..OUTPUT_CAP];
    let end = cut.iter().rposition(|b| *b == b'\n').map_or(OUTPUT_CAP, |i| i + 1);
    (String::from_utf8_lossy(&bytes[..end]).into_owned(), true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_words_do_not_say_the_cell_has_no_network() {
        assert!(!WORDS.contains("and no network") && WORDS.contains("internet") && WORDS.contains("not this machine") && WORDS.contains("commands"), "{WORDS}");
    }

    #[test]
    fn codexs_words_say_what_is_different_about_its_sandbox_and_its_key() {
        let said = words("codex", false);
        assert!(
            said.contains("no network") && said.contains("whole cell") && said.contains("holds nothing of yours") && said.contains("OpenAI API key") && said.contains("bills"),
            "{said}"
        );
        assert!(!said.contains("domains you allowed"), "Codex takes no list of domains: {said}");
        assert_eq!((words("claude", false), words("other", false), words("claude", true)), (WORDS, WORDS, WORDS));
        assert_ne!(CODEX_WORDS, WORDS);
        // ChatGPT's words say whose usage limits it uses in place of API cost, and keep the sign-in out of the commands' reach.
        let chatgpt = words("codex", true);
        assert!(
            chatgpt.contains("ChatGPT subscription")
                && chatgpt.contains("usage limits")
                && chatgpt.contains("your Codex on this machine")
                && !chatgpt.contains("bills")
                && !chatgpt.contains("API key"),
            "{chatgpt}"
        );
        assert!(chatgpt.contains("no network") && chatgpt.contains("whole cell") && chatgpt.contains("holds nothing of yours"), "{chatgpt}");
    }

    #[test]
    fn the_session_the_cell_names_is_marked_only_when_it_is_a_uuid_this_machine_does_not_have_and_a_failed_mark_says_so() {
        let id = "claude:0190d3e0-0000-7000-8000-00000000c0de";
        let marks = std::cell::RefCell::new(Vec::new());
        let mark = |s: &str| {
            marks.borrow_mut().push(s.to_owned());
            Ok(())
        };
        assert_eq!(mark_named(Some(id), "claude", |_| false, mark), Ok(None));
        assert_eq!(*marks.borrow(), [id]);
        marks.borrow_mut().clear();
        // None named: nothing to mark. A forged or odd id is not marked, and a real session's is left alone.
        assert_eq!(mark_named(None, "claude", |_| false, mark), Ok(None));
        for odd in [
            "claude:not-a-uuid",
            "claude:../../etc",
            "codex:0190d3e0-0000-7000-8000-00000000c0de",
            "0190d3e0-0000-7000-8000-00000000c0de",
            "claude:0190d3e0-0000-7000-8000-00000000c0dg",
        ] {
            let said = mark_named(Some(odd), "claude", |_| false, mark).expect("not an error").expect("and not marked");
            assert!(said.contains("not marked") || said.contains("was not marked"), "{odd}: {said}");
        }
        let said = mark_named(Some(id), "claude", |s| s == id, mark).expect("not an error").expect("left alone");
        assert!(said.contains("already has"), "{said}");
        assert!(marks.borrow().is_empty(), "no mark was made: {:?}", marks.borrow());
        // A mark the store won't keep is an error that says the session is not to be resumed.
        let why = mark_named(Some(id), "claude", |_| false, |_| Err("disk full".into())).expect_err("an error");
        assert!(why.contains("isn't marked") && why.contains("must not be resumed") && why.contains("disk full"), "{why}");
    }

    #[test]
    fn the_thread_codex_names_is_marked_under_its_own_prefix_and_never_under_claudes() {
        let thread = "codex:019a0000-aaaa-bbbb-cccc-000000000001";
        let marks = std::cell::RefCell::new(Vec::new());
        let mark = |s: &str| {
            marks.borrow_mut().push(s.to_owned());
            Ok(())
        };
        assert_eq!(mark_named(Some(thread), "codex", |_| false, mark), Ok(None));
        assert_eq!(*marks.borrow(), [thread]);
        marks.borrow_mut().clear();
        // A Claude Code id from a Codex run, or the reverse, is a name the cell made up.
        for (named, app) in [("claude:0190d3e0-0000-7000-8000-00000000c0de", "codex"), (thread, "claude"), ("codex:../../etc", "codex")] {
            let said = mark_named(Some(named), app, |_| false, mark).expect("not an error").expect("not marked");
            assert!(said.contains("was not marked"), "{named}: {said}");
        }
        // A thread this machine already has is left alone.
        assert!(mark_named(Some(thread), "codex", |s| s == thread, mark).expect("not an error").is_some_and(|w| w.contains("already has")));
        assert!(marks.borrow().is_empty());
    }

    #[test]
    fn output_past_the_cap_is_cut_at_a_line_and_said_to_be() {
        let line = format!("{}\n", "x".repeat(99));
        let big = line.repeat(OUTPUT_CAP / 100 + 5);
        let (text, cut) = capped(big.as_bytes());
        assert!(cut && text.len() <= OUTPUT_CAP && text.ends_with('\n') && text.len() % 100 == 0, "{}", text.len());
        let (text, cut) = capped(b"{}\n");
        assert_eq!((text.as_str(), cut), ("{}\n", false));
    }
}
