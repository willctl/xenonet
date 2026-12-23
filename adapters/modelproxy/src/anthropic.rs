//! What a Messages API request may hold. The lists are of what is let
//! through, so what Anthropic adds later is refused by name until it has
//! been looked at. They were read off the requests Claude Code 2.1.357
//! sends (tests/fixtures) and the Messages API's own reference.

use crate::refusal::{Name, Refusal};
use crate::rules::{kind, known, list, object, only, within, Checked, Object};
use serde_json::Value;

const FIELDS: [&str; 18] = [
    "model",
    "messages",
    "system",
    "max_tokens",
    "metadata",
    "stop_sequences",
    "stream",
    "temperature",
    "top_k",
    "top_p",
    "tools",
    "tool_choice",
    "thinking",
    "output_config",
    "output_format",
    "context_management",
    "service_tier",
    "cache_control",
];

pub(crate) fn check(body: &Value) -> Checked {
    let o = object(body, "the request")?;
    if o.contains_key("container") {
        return Err(Refusal::Stored(Name::new("container")));
    }
    known(o, &FIELDS)?;
    if !o.get("model").is_some_and(Value::is_string) {
        return Err(Refusal::Shape("model"));
    }
    for (k, v) in o {
        match k.as_str() {
            "messages" => list(v, "messages")?.iter().try_for_each(message)?,
            "system" => content(v)?,
            "tools" => list(v, "tools")?.iter().try_for_each(tool)?,
            "output_config" => output_config(v)?,
            // Text for Anthropic alone, and a schema for the answer.
            "metadata" | "output_format" => {}
            _ => within(v)?,
        }
    }
    Ok(())
}

/// A message can carry tools and effort of its own in some betas, so its
/// fields are listed too.
fn message(v: &Value) -> Checked {
    let m = object(v, "a message")?;
    known(m, &["role", "content", "output_config"])?;
    m.get("output_config").map_or(Ok(()), output_config)?;
    content(m.get("content").ok_or(Refusal::Shape("a message"))?)
}

/// How hard to think and the shape of the answer, whose schema is text here.
fn output_config(v: &Value) -> Checked {
    if v.is_null() {
        return Ok(());
    }
    only(object(v, "output_config")?, &["effort", "format", "task_budget"], &["format"])
}

fn content(v: &Value) -> Checked {
    if v.is_string() {
        return Ok(());
    }
    list(v, "content")?.iter().try_for_each(block)
}

fn block(v: &Value) -> Checked {
    let b = object(v, "a content block")?;
    let keys: &[&str] = match kind(b, "a content block")? {
        // What a tool was called with is only text to the model.
        Some("tool_use") => return only(b, &["type", "id", "name", "input", "caller", "cache_control"], &["input"]),
        Some("tool_result") => {
            if let Some(inner) = b.get("content") {
                content(inner)?;
            }
            &["type", "tool_use_id", "content", "is_error", "status", "cache_control"]
        }
        Some("image") => {
            source(b)?;
            &["type", "source", "cache_control"]
        }
        Some("document") => {
            source(b)?;
            &["type", "source", "title", "context", "citations", "cache_control"]
        }
        Some("search_result") => {
            content(b.get("content").ok_or(Refusal::Shape("a content block"))?)?;
            &["type", "source", "title", "content", "citations", "cache_control"]
        }
        Some("text") => &["type", "text", "citations", "cache_control"],
        Some("thinking") => &["type", "thinking", "signature"],
        Some("redacted_thinking") => &["type", "data"],
        Some("tool_reference") => &["type", "tool_name", "cache_control"],
        Some(other) => return Err(Refusal::Content(Name::new(other))),
        None => return Err(Refusal::Shape("a content block")),
    };
    only(b, keys, &[])
}

/// An image's or document's source holds the bytes, the text or more
/// blocks, never an address or the id of a file kept at Anthropic.
fn source(b: &Object) -> Checked {
    let s = object(b.get("source").ok_or(Refusal::Shape("a source"))?, "a source")?;
    match kind(s, "a source")? {
        Some("base64" | "text") => only(s, &["type", "media_type", "data"], &[]),
        Some("content") => {
            content(s.get("content").ok_or(Refusal::Shape("a source"))?)?;
            only(s, &["type", "content"], &[])
        }
        Some("url") => Err(Refusal::ByUrl),
        Some("file") => Err(Refusal::Stored(Name::new("file"))),
        Some(other) => Err(Refusal::Content(Name::new(other))),
        None => Err(Refusal::Shape("a source")),
    }
}

/// The tools the run itself runs: its own, and Anthropic's client tools,
/// by family and date (`bash_20250124`).
const CLIENT_TOOLS: [&str; 4] = ["bash_", "text_editor_", "memory_", "computer_"];

fn tool(v: &Value) -> Checked {
    let t = object(v, "a tool")?;
    let own = match kind(t, "a tool")? {
        None | Some("custom") => true,
        Some(k) => {
            let client = CLIENT_TOOLS.iter().any(|f| k.strip_prefix(f).is_some_and(|date| date.len() == 8 && date.bytes().all(|b| b.is_ascii_digit())));
            if !client {
                return Err(Refusal::ServerTool(Name::new(k)));
            }
            false
        }
    };
    if own {
        return only(
            t,
            &["type", "name", "description", "input_schema", "input_examples", "cache_control", "defer_loading", "strict", "eager_input_streaming"],
            &["input_schema", "input_examples"],
        );
    }
    only(t, &["type", "name", "cache_control", "defer_loading", "strict", "max_characters", "display_width_px", "display_height_px", "display_number", "enable_zoom"], &[])
}
