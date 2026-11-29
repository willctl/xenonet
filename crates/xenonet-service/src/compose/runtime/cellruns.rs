//! A start in a cell: the person's own `confine: cell` start of Claude Code
//! on this machine (docs/design/confinement.md, "A run in a cell").
//!
//! The run is one turn in a clone of the prepared cell. What it keeps here
//! is a record of its own, not a session Claude Code wrote: under XenoNet's
//! state folder (`cells/runs/<id>/`), in no folder XenoNet tails or Claude
//! Code reads, holding the prompt, the state, the last message, the denials
//! and the files added, changed and removed against what was staged, with
//! the cell's stream-json output beside it (capped) and the manifest. The
//! store marks the run "confined: cell" before it begins, so it is never
//! resumed, copied, woken or messaged (`sandbox::refuse_cell`).

use crate::cells::claude::{ClaudeOutcome, ClaudeRun};
use crate::cells::token::RunsToken;
use crate::cells::CellRunner;
use crate::compose::runtime::starts::Answer;
use crate::compose::runtime::Runtime;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use xenonet_engine::confine::{plan, wall_for_identity, CellRequest, ConfineError};
use xenonet_engine::delivery::starts;
use xenonet_text::time::now_ms;

/// The most of a run's stream-json output that is kept: 1 MiB, cut at a
/// line, with the record saying so.
pub const OUTPUT_CAP: usize = 1 << 20;

/// A turn in a cell ends after this long, like any other turn.
const DEADLINE: Duration = Duration::from_mins(30);

/// Why a start in a cell is only the person's own, at their own console, on
/// this machine.
pub const NOT_HERE: &str =
    "a start in a cell is for your own console's starts on this machine: an intent's run, a delegated start and one asked for from another machine don't run in a cell";

/// Where the records are.
pub fn dir(w: &Runtime) -> PathBuf {
    Path::new(&w.setup.state_dir).join("cells").join("runs")
}

/// The runner for starts in a cell: the one a test gave, else one on
/// Adytum's folder and Lima.
fn runner(w: &Runtime) -> Result<Arc<CellRunner>, String> {
    if let Some(r) = w.starts.cells_runner() {
        return Ok(r);
    }
    if cfg!(windows) {
        return Err("a start in a cell isn't available on Windows: Adytum makes its cells with Lima, which runs on macOS and Linux".into());
    }
    let home = adytum::home().ok_or("Adytum's folder can't be found, so a start in a cell has nowhere to keep its cells")?;
    let made = Arc::new(CellRunner::lima(home, CellRunner::claude_apps()).map_err(|e| e.to_string())?);
    w.starts.set_cells(made.clone());
    Ok(made)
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
    let prepared = runner(w)?.prepared(&wall).map_err(|e| e.to_string())?;
    Ok(json!({ "wall": wall.as_str(), "supported": true, "prepared": prepared }))
}

/// Starts the run in a cell and returns at once, with the run's id; the end
/// is told through `answer` as any start's is.
pub fn start(w: &Runtime, by: &Value, cwd: &str, prompt: &str, app: &str, answer: Answer) -> Result<Value, String> {
    if app != "claude" {
        return Err(format!("only Claude Code runs in a cell yet, and {app} was asked for"));
    }
    let runner = runner(w)?;
    let Some(g) = crate::compose::runtime::ground::ground(w, None) else { return Err("this machine's governance isn't plugged in, so it starts nothing".into()) };
    let person =
        g.facts.identity.person_id().and_then(|p| xenonet_authz::PersonId::new(&p).ok()).ok_or("this machine has no identity of yours yet, and a cell run is behind your wall")?;
    let wall = wall_for_identity(&person).map_err(|e| e.to_string())?;
    // Refused here, in words, before anything is made: the same two
    // refusals the runner would make.
    let Some(prepared) = runner.prepared(&wall).map_err(|e| e.to_string())? else {
        return Err(ConfineError::NotPrepared { wall: wall.to_string() }.to_string());
    };
    if let Some(why) = prepared.stale() {
        return Err(why);
    }
    let token = crate::compose::runtime::starts::run_token(w).map(RunsToken::new).filter(RunsToken::is_one_line).ok_or_else(|| ConfineError::NoSignIn.to_string())?;
    let protected = [adytum::home().unwrap_or_default(), PathBuf::from(&w.setup.state_dir)];
    let planned = plan(
        &*runner,
        &CellRequest {
            wall: wall.as_str(),
            signer_id: &person,
            app,
            args: &[],
            stdin: Some(prompt.as_bytes()),
            project: Path::new(cwd),
            protected: &protected,
            offered_env: &[],
            host_home: &w.setup.home,
            copy_out: true,
            keep: false,
            deadline: Some(DEADLINE),
        },
    )
    .map_err(|e| e.to_string())?;
    let world = w.arc().ok_or("this XenoNet can't run a start in the background")?;
    let id = format!("cell_{}", crate::compose::runtime::starts::uuid()?);
    // No mark, no record, no run.
    crate::compose::runtime::sandbox::mark_cell(w, &id)?;
    let folder = xenonet_os::paths::tilde(cwd, &w.setup.home);
    let now = now_ms();
    let record = json!({ "id": id, "app": app, "confined": "cell", "folder": cwd, "prompt": prompt, "state": "running", "at": now, "by": by });
    let file = dir(w).join(&id);
    save(&file, "record.json", &record).map_err(|e| format!("the run's record couldn't be kept ({e}), and a cell run that can't be recorded isn't started"))?;
    let (run_id, run_folder) = (id.clone(), folder.clone());
    std::thread::spawn(move || {
        let ran = runner.run_claude(&ClaudeRun { plan: &planned, token: &token, domains: &[] });
        end(&world, &file, record, &run_id, &run_folder, ran, &answer);
    });
    let words = "It runs once, in a sealed cell, with Claude Code's own sandbox inside it and no network. What it changes comes back for you to look at; nothing reaches your folder until you apply it.";
    Ok(json!({ "session": id, "agent": null, "pid": null, "folder": folder, "app": app, "cell": true, "sandbox": { "domains": [], "words": words } }))
}

/// Writes one of a run's files, private to the person.
fn save(dir: &Path, name: &str, value: &Value) -> std::io::Result<()> {
    let text = format!("{}\n", serde_json::to_string_pretty(value).unwrap_or_default());
    let part = dir.join(format!("{name}.part"));
    crate::compose::runtime::sandbox::write_private(&part, &text).and_then(|()| std::fs::rename(&part, dir.join(name)))
}

/// The end of a run: its record and files kept, then told.
fn end(w: &Runtime, dir: &Path, mut record: Value, id: &str, folder: &str, ran: Result<ClaudeOutcome, ConfineError>, answer: &Answer) {
    let minutes = ((now_ms() - record["at"].as_f64().unwrap_or(0.0)) / 60e3).round();
    let mut body = json!({ "session": id, "minutes": minutes, "app": "claude", "live": false, "cell": true, "folder": folder });
    record["ended"] = json!(now_ms());
    match ran {
        Ok(out) => {
            let (text, capped) = capped(&out.stdout);
            let finish = starts::finish("claude", &text);
            let signed_out = starts::signed_out("claude", &text);
            let named = starts::session_of("claude", &text);
            // The session Claude Code named in the cell is marked too, so
            // it is not taken up by its own id either.
            if let Some(sid) = &named {
                if let Err(why) = crate::compose::runtime::sandbox::mark_cell(w, sid) {
                    w.log("warn", "start.cell", &why);
                }
            }
            let mut said = crate::compose::runtime::starts::end_body(w, "claude", Some(&id.to_string()), finish.as_ref(), out.stderr.trim(), false, signed_out, minutes, false);
            if finish.is_none() && !signed_out && (out.timed_out || out.status != Some(0)) {
                said["outcome"] = json!("failed");
                said["reason"] =
                    json!(if out.timed_out { "it ran half an hour, the most a turn runs".to_string() } else { format!("Claude Code exited with {:?} in the cell", out.status) });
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
    if let Err(e) = save(dir, "record.json", &record) {
        w.log("warn", "start.cell", &format!("{id}'s record couldn't be kept: {e}"));
    }
    answer(w, "ended", body);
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
    fn output_past_the_cap_is_cut_at_a_line_and_said_to_be() {
        let line = format!("{}\n", "x".repeat(99));
        let big = line.repeat(OUTPUT_CAP / 100 + 5);
        let (text, cut) = capped(big.as_bytes());
        assert!(cut && text.len() <= OUTPUT_CAP && text.ends_with('\n') && text.len() % 100 == 0, "{}", text.len());
        let (text, cut) = capped(b"{}\n");
        assert_eq!((text.as_str(), cut), ("{}\n", false));
    }
}
