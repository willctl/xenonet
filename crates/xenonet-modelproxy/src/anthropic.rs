//! What a Messages API request may hold. The lists are of what is let
//! through, so what Anthropic adds later is refused by name until it has
//! been looked at. They were read off the requests Claude Code 2.1.357
//! sends (tests/fixtures) and the Messages API's own reference.

use crate::refusal::{Name, Refusal};
use crate::rules::{kind, known, list, nothing_to_fetch, object, Checked, Object};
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
            // Text for Anthropic alone, and a schema for the answer.
            "metadata" | "output_config" | "output_format" => {}
            _ => {
                if let Some(o) = v.as_object() {
                    nothing_to_fetch(o, &[])?;
                }
            }
        }
    }
    Ok(())
}

/// A message can carry tools and effort of its own in some betas, so its
/// fields are listed too.
fn message(v: &Value) -> Checked {
    let m = object(v, "a message")?;
    known(m, &["role", "content", "output_config"])?;
    content(m.get("content").ok_or(Refusal::Shape("a message"))?)
}

fn content(v: &Value) -> Checked {
    if v.is_string() {
        return Ok(());
    }
    list(v, "content")?.iter().try_for_each(block)
}

fn block(v: &Value) -> Checked {
    let b = object(v, "a content block")?;
    match kind(b, "a content block")? {
        Some("tool_use") => return nothing_to_fetch(b, &["input"]),
        Some("tool_result") => {
            if let Some(inner) = b.get("content") {
                content(inner)?;
            }
        }
        Some("image" | "document") => source(b)?,
        Some("search_result") => content(b.get("content").ok_or(Refusal::Shape("a content block"))?)?,
        Some("text" | "thinking" | "redacted_thinking" | "tool_reference") => {}
        Some(other) => return Err(Refusal::Content(Name::new(other))),
        None => return Err(Refusal::Shape("a content block")),
    }
    nothing_to_fetch(b, &[])
}

/// An image's or document's source holds the bytes, the text or more
/// blocks, never an address or the id of a file kept at Anthropic.
fn source(b: &Object) -> Checked {
    let s = object(b.get("source").ok_or(Refusal::Shape("a source"))?, "a source")?;
    match kind(s, "a source")? {
        Some("base64" | "text") => Ok(()),
        Some("content") => content(s.get("content").ok_or(Refusal::Shape("a source"))?),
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
        known(t, &["type", "name", "description", "input_schema", "input_examples", "cache_control", "defer_loading", "strict", "eager_input_streaming"])?;
        return nothing_to_fetch(t, &["input_schema", "input_examples"]);
    }
    known(t, &["type", "name", "cache_control", "defer_loading", "strict", "max_characters", "display_width_px", "display_height_px", "display_number", "enable_zoom"])?;
    nothing_to_fetch(t, &[])
}
