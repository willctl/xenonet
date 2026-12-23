//! The bounds on what runs with nobody watching, and the off-switch
//! (docs/design/confinement.md, "How long a run may go on"): the limits every
//! run starts with (`xenonet runs limits`), what is running (`runs list`),
//! and stopping one run, or everything (`runs stop`). What a limit is and
//! what reaching one means are the engine's (`delivery::limits`); ending the
//! processes is the runner's (`runs`) and the cell runner's (`cellruns`).
//!
//! All of it is the person's: the routes refuse it from under an agent, so
//! nothing that is held to a limit can move it.

use crate::compose::runtime::{cellruns, Runtime};
use serde_json::{json, Value};
use xenonet_engine::delivery::limits::{self, Ended, Limits};
use xenonet_text::time::now_ms;

/// What a run that starts now is held to, or why none may start.
pub fn limits(w: &Runtime) -> Result<Limits, String> {
    w.store.0.db().setting(limits::SETTING).map_err(|e| e.message).and_then(|v| limits::read(&v)).map_err(|why| limits::unreadable(&why))
}

/// Keeps a session XenoNet held open as ended for good, so it isn't resumed
/// headless in place of the turn that was ended.
pub fn for_good(w: &Runtime, session: &str, why: Ended) {
    if let Some(r) = w.router.resume.as_ref() {
        r.runner.end_for_good(session, why, now_ms());
    }
}

/// Puts what ended a run in the receipt of its end: a failure, with the
/// reason in XenoNet's words and the limit by its name.
pub fn tell(body: &mut Value, why: Ended, limits: Limits) {
    body["outcome"] = json!("failed");
    body["reason"] = json!(why.words(limits));
    body["limit"] = json!(why.as_str());
}

/// The API's `list`, `limits`, `set-limits`, `clear-limits`, `stop` (`run` in
/// the body) and `stop-all`.
pub fn api(w: &Runtime, action: &str, body: &Value) -> Result<Value, (u16, String)> {
    match action {
        "list" => Ok(json!({ "runs": list(w), "paused": w.policy.with(|p, _| p.paused()) })),
        "limits" => limits(w).map(|l| l.json()).map_err(|why| (409, why)),
        "set-limits" => {
            // Over the ones in place, or the defaults for ones that can't be
            // read: that is how the person mends them.
            let next = limits::change(limits(w).unwrap_or_default(), body).map_err(|why| (400, why))?;
            keep(w, Some(&next.json()))?;
            Ok(next.json())
        }
        "clear-limits" => {
            keep(w, None)?;
            Ok(Limits::default().json())
        }
        "stop" => {
            let id = body["run"].as_str().filter(|s| !s.is_empty()).ok_or((400, "say which run: run".to_string()))?;
            stop(w, id)
        }
        "stop-all" => stop_all(w),
        _ => Err((404, format!("no such action: {action}"))),
    }
}

fn keep(w: &Runtime, v: Option<&Value>) -> Result<(), (u16, String)> {
    w.store.0.db().set_setting(limits::SETTING, v).map_err(|e| (500, format!("the limits couldn't be kept: {}", e.message)))?;
    w.log("info", "runs.limits", &format!("runs that start from now on are held to {}", v.map_or_else(|| "the default limits".to_string(), ToString::to_string)));
    Ok(())
}

/// What runs here with nobody watching, newest last: each with the id that
/// stops it, its app and session, when it started and its limits.
fn list(w: &Runtime) -> Vec<Value> {
    let mut out = Vec::new();
    if let Some(r) = w.router.resume.as_ref() {
        for run in r.runner.under_way() {
            out.push(json!({
                "id": run.id, "app": run.app, "session": r.runner.session_of(&run.key), "at": xenonet_text::json::number(run.at),
                "limits": run.limits.json(), "in": "machine",
            }));
        }
    }
    for run in cellruns::running(w) {
        out.push(json!({ "id": run["id"], "app": run["app"], "session": null, "at": run["at"], "limits": run["limits"], "in": "cell" }));
    }
    if let Some(side) = w.acp.get() {
        for agent in side.open() {
            out.push(json!({ "id": agent, "app": agent.split(':').next(), "session": agent, "at": null, "limits": null, "in": "acp" }));
        }
    }
    out.sort_by(|a, b| a["at"].as_f64().unwrap_or(0.0).total_cmp(&b["at"].as_f64().unwrap_or(0.0)));
    out
}

/// Stops one run, by its id or its session's, and leaves the others be.
fn stop(w: &Runtime, id: &str) -> Result<Value, (u16, String)> {
    let done = |id: &str| {
        w.log("info", "runs.stop", &format!("{id} was stopped"));
        Ok(json!({ "ok": true, "stopped": [id] }))
    };
    if let Some(r) = w.router.resume.as_ref() {
        let run = r.runner.under_way().into_iter().find(|x| x.id == id || r.runner.session_of(&x.key).as_deref() == Some(id));
        if run.is_some_and(|run| r.runner.stop(&run.key)) {
            return done(id);
        }
    }
    // On the map a cell run's id has its app before it.
    let bare = id.split_once(':').map_or(id, |(_, rest)| rest);
    if cellruns::stop(w, bare, Ended::Stopped).map_err(|why| (409, why))? {
        return done(bare);
    }
    if w.acp.get().is_some_and(|side| side.stop(id)) {
        for_good(w, id, Ended::Stopped);
        return done(id);
    }
    Err((404, format!("{} isn't running here: xenonet runs list has what is", xenonet_text::shown::escape(id, false))))
}

/// Stops everything that runs here unattended. XenoNet is paused first, so
/// nothing starts behind it: what was being started when this was asked sees
/// the pause and ends (`starts::run_turn`, `cellruns::start`). Starting again
/// is the person's: `xenonet live resume`.
///
/// It stops what XenoNet started. A session the person runs themselves, and
/// an actor's own program, are not XenoNet's to end; while it is paused they
/// can start nothing here.
fn stop_all(w: &Runtime) -> Result<Value, (u16, String)> {
    let paused = w.policy.with(|p, h| p.set_paused(h, true, "you"));
    let started = now_ms();
    let runs = w.router.resume.as_ref().map_or(0, |r| r.runner.stop_all());
    let mut wrong: Vec<String> = Vec::new();
    let mut cells = 0;
    for run in cellruns::running(w) {
        match cellruns::stop(w, run["id"].as_str().unwrap_or_default(), Ended::StoppedAll) {
            Ok(true) => cells += 1,
            Ok(false) => {}
            Err(why) => wrong.push(why),
        }
    }
    let open = w.acp.get().map_or(0, |side| side.open().iter().filter(|a| side.stop(a)).inspect(|a| for_good(w, a, Ended::StoppedAll)).count());
    // Said last, once all that could be stopped was: the pause not being kept
    // matters, since what is stopped could then be followed by another.
    if paused.is_err() {
        wrong.push("the pause couldn't be kept, so something new may start: try xenonet live pause".into());
    }
    w.log("warn", "runs.stop-all", &format!("everything unattended was stopped: {runs} runs, {cells} in cells, {open} open sessions, in {:.0} ms", now_ms() - started));
    Ok(json!({ "ok": wrong.is_empty(), "stopped": { "runs": runs, "cells": cells, "sessions": open }, "paused": w.policy.with(|p, _| p.paused()), "wrong": wrong }))
}
