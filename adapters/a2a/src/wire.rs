//! An outside agent's JSON, made to fit a2a-lf's types.
//!
//! A2A 1.0's JSON is ProtoJSON: a field that's empty is left out, and a
//! reader takes an absent one as empty and passes over what it doesn't
//! know. a2a-lf's types are stricter. They want every required field
//! there, a part to hold something, and each state and role to be one they
//! know, so one empty last chunk from an agent on the Python or the
//! JavaScript SDK would end a delegation with an error. What XenoNet reads
//! of an event is filled in here first, and what it never reads (metadata,
//! extensions, times, history, file bytes) is left out, so nothing wrong
//! there can lose a task either.
//!
//! What names a task isn't filled in: an event with no task id is still
//! one A2A doesn't say.

use ::a2a::{AgentCard, Role, StreamResponse, Task, TaskState};
use serde_json::{json, Map, Value};

const STATE: &str = "TASK_STATE_UNSPECIFIED";
const ROLE: &str = "ROLE_UNSPECIFIED";
/// What a card may say that XenoNet doesn't read. The person gives an
/// agent's token at the window, whatever the schemes say, and nobody checks
/// a signature here: the card is pinned. The schemes matter, since the
/// JavaScript SDK (1.3.0) serves them in its own form, which isn't A2A's.
const CARD_UNREAD: [&str; 3] = ["securitySchemes", "securityRequirements", "signatures"];
const SKILL_UNREAD: [&str; 1] = ["securityRequirements"];

/// A field that's there and isn't null.
fn take(o: &mut Map<String, Value>, key: &str) -> Option<Value> {
    o.remove(key).filter(|v| !v.is_null())
}

fn text(o: &mut Map<String, Value>, key: &str) -> Value {
    json!(take(o, key).as_ref().and_then(Value::as_str).unwrap_or(""))
}

/// An enum's value when the type reads it, else its zero: a state newer
/// than a2a-lf says nothing, where the task goes on.
fn known(v: Option<Value>, reads: fn(Value) -> bool, zero: &str) -> Value {
    v.filter(|v| reads(v.clone())).unwrap_or_else(|| json!(zero))
}

/// The parts that hold something. File bytes are left out, since XenoNet
/// says there was a file and passes none on.
fn parts(v: Option<Value>) -> Value {
    let Some(Value::Array(list)) = v else { return json!([]) };
    let kept = list.iter().filter_map(|p| {
        let has = |k: &str| p.get(k).is_some_and(|v| !v.is_null());
        match p.get("text") {
            Some(Value::String(t)) => Some(json!({ "text": t })),
            _ if has("raw") => Some(json!({ "raw": "" })),
            _ if has("url") => Some(json!({ "url": "" })),
            // A null here is data too.
            _ => p.get("data").map(|_| json!({ "data": null })),
        }
    });
    Value::Array(kept.collect())
}

fn message(v: Value) -> Value {
    let Value::Object(mut o) = v else { return v };
    json!({
        "messageId": text(&mut o, "messageId"),
        "contextId": take(&mut o, "contextId"),
        "taskId": take(&mut o, "taskId"),
        "role": known(take(&mut o, "role"), |v| serde_json::from_value::<Role>(v).is_ok(), ROLE),
        "parts": parts(take(&mut o, "parts")),
    })
}

fn status(v: Option<Value>) -> Value {
    let Some(Value::Object(mut o)) = v else { return json!({ "state": STATE }) };
    json!({ "state": known(take(&mut o, "state"), |v| serde_json::from_value::<TaskState>(v).is_ok(), STATE), "message": take(&mut o, "message").map(message) })
}

fn artifact(v: Value) -> Value {
    let Value::Object(mut o) = v else { return v };
    json!({ "artifactId": text(&mut o, "artifactId"), "parts": parts(take(&mut o, "parts")) })
}

fn task_value(v: Value) -> Value {
    let Value::Object(mut o) = v else { return v };
    let artifacts = match take(&mut o, "artifacts") {
        Some(Value::Array(l)) => Value::Array(l.into_iter().map(artifact).collect()),
        _ => Value::Null,
    };
    json!({ "id": take(&mut o, "id"), "contextId": text(&mut o, "contextId"), "status": status(take(&mut o, "status")), "artifacts": artifacts })
}

/// An agent's Agent Card.
pub fn card(mut v: Value) -> serde_json::Result<AgentCard> {
    if let Some(o) = v.as_object_mut() {
        for k in CARD_UNREAD {
            o.remove(k);
        }
        for s in o.get_mut("skills").and_then(Value::as_array_mut).into_iter().flatten().filter_map(Value::as_object_mut) {
            for k in SKILL_UNREAD {
                s.remove(k);
            }
            for k in ["id", "name", "description"] {
                let t = text(s, k);
                s.insert(k.into(), t);
            }
            let tags = take(s, "tags").unwrap_or_else(|| json!([]));
            s.insert("tags".into(), tags);
        }
    }
    serde_json::from_value(v)
}

/// One event of a stream, or None for a kind XenoNet doesn't know, which
/// it passes over.
pub fn event(v: Value) -> serde_json::Result<Option<StreamResponse>> {
    let Value::Object(mut o) = v else { return serde_json::from_value(v).map(Some) };
    let event = if let Some(t) = take(&mut o, "task") {
        StreamResponse::Task(serde_json::from_value(task_value(t))?)
    } else if let Some(m) = take(&mut o, "message") {
        StreamResponse::Message(serde_json::from_value(message(m))?)
    } else if let Some(u) = take(&mut o, "statusUpdate") {
        let Value::Object(mut u) = u else { return serde_json::from_value(u).map(Some) };
        let u = json!({ "taskId": take(&mut u, "taskId"), "contextId": text(&mut u, "contextId"), "status": status(take(&mut u, "status")) });
        StreamResponse::StatusUpdate(serde_json::from_value(u)?)
    } else if let Some(u) = take(&mut o, "artifactUpdate") {
        let Value::Object(mut u) = u else { return serde_json::from_value(u).map(Some) };
        let whole = artifact(take(&mut u, "artifact").unwrap_or_else(|| json!({})));
        let u = json!({ "taskId": take(&mut u, "taskId"), "contextId": text(&mut u, "contextId"), "artifact": whole, "append": take(&mut u, "append") });
        StreamResponse::ArtifactUpdate(serde_json::from_value(u)?)
    } else {
        return Ok(None);
    };
    Ok(Some(event))
}

/// A task, as GetTask and CancelTask answer it.
pub fn task(v: Value) -> serde_json::Result<Task> {
    serde_json::from_value(task_value(v))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_empty_may_be_left_out() {
        let last = json!({ "artifactUpdate": { "taskId": "t", "contextId": "c", "artifact": { "artifactId": "a" }, "append": true, "lastChunk": true } });
        assert!(serde_json::from_value::<StreamResponse>(last.clone()).is_err(), "a2a-lf takes it now: this module may not be needed");
        let Some(StreamResponse::ArtifactUpdate(u)) = event(last).unwrap() else { panic!() };
        assert!(u.artifact.parts.is_empty() && u.append == Some(true));
        let bare = json!({ "statusUpdate": { "taskId": "t", "status": { "state": "TASK_STATE_WORKING", "message": { "role": "ROLE_AGENT" }, "timestamp": "today" } } });
        let Some(StreamResponse::StatusUpdate(u)) = event(bare).unwrap() else { panic!() };
        assert_eq!((u.status.state, u.context_id.as_str()), (TaskState::Working, ""));
        let t = task(json!({ "id": "t", "status": {}, "artifacts": null })).unwrap();
        assert_eq!(t.status.state, TaskState::Unspecified);
    }

    #[test]
    fn what_is_new_is_passed_over() {
        assert!(event(json!({ "progressUpdate": { "taskId": "t" } })).unwrap().is_none());
        let Some(StreamResponse::StatusUpdate(u)) = event(json!({ "statusUpdate": { "taskId": "t", "contextId": "c", "status": { "state": "TASK_STATE_PAUSED" } } })).unwrap()
        else {
            panic!()
        };
        assert_eq!(u.status.state, TaskState::Unspecified, "it goes on, as working does");
        let m = json!({ "message": { "messageId": "m", "role": "ROLE_OTHER", "parts": [{}, { "video": "x" }, { "text": "hi" }, { "raw": "not base64!" }, { "data": null }] } });
        let Some(StreamResponse::Message(m)) = event(m).unwrap() else { panic!() };
        assert_eq!(m.parts.len(), 3, "the text, the file and the data");
    }

    #[test]
    fn an_event_that_names_no_task_isnt_filled_in() {
        for v in [
            json!({ "task": { "contextId": "c", "status": { "state": "TASK_STATE_WORKING" } } }),
            json!({ "statusUpdate": { "contextId": "c", "status": {} } }),
            json!({ "artifactUpdate": { "artifact": {} } }),
            json!({ "task": "t" }),
            json!("task"),
        ] {
            assert!(event(v.clone()).is_err(), "{v}");
        }
        assert!(task(json!({ "status": {} })).is_err());
    }
}
