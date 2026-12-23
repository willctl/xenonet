//! What a Responses API request may hold, listed the same way. Read off the
//! requests Codex 0.180.0 sends (tests/fixtures) and the Responses API's own
//! reference. Codex declares its tools inside `input` (`additional_tools`)
//! as well as in `tools`, so both are looked at.

use crate::refusal::{Name, Refusal};
use crate::rules::{inline_image, kind, known, list, nothing_to_fetch, object, Checked, Object};
use serde_json::Value;

const FIELDS: [&str; 21] = [
    "model",
    "input",
    "instructions",
    "stream",
    "stream_options",
    "tools",
    "tool_choice",
    "parallel_tool_calls",
    "reasoning",
    "store",
    "include",
    "prompt_cache_key",
    "text",
    "client_metadata",
    "metadata",
    "service_tier",
    "max_output_tokens",
    "temperature",
    "top_p",
    "truncation",
    "safety_identifier",
];

pub(crate) fn check(body: &Value) -> Checked {
    let o = object(body, "the request")?;
    // What these hold is at OpenAI, tools and addresses included.
    if let Some(k) = ["previous_response_id", "conversation", "prompt"].into_iter().find(|k| o.contains_key(*k)) {
        return Err(Refusal::Stored(Name::new(k)));
    }
    known(o, &FIELDS)?;
    if !o.get("model").is_some_and(Value::is_string) {
        return Err(Refusal::Shape("model"));
    }
    for (k, v) in o {
        match k.as_str() {
            "input" if v.is_string() => {}
            "input" => list(v, "input")?.iter().try_for_each(item)?,
            "tools" => tools(v)?,
            // Text for OpenAI alone, and a schema for the answer.
            "metadata" | "client_metadata" | "text" => {}
            _ => {
                if let Some(o) = v.as_object() {
                    nothing_to_fetch(o, &[])?;
                }
            }
        }
    }
    Ok(())
}

/// What Codex notes about an item for itself.
const NOTE: &str = "internal_chat_message_metadata_passthrough";

fn item(v: &Value) -> Checked {
    let i = object(v, "an input item")?;
    match kind(i, "an input item")? {
        // A message may leave its type out.
        Some("message") | None if i.contains_key("role") => {
            known(i, &["type", "id", "role", "content", "status", "phase", NOTE])?;
            parts(i.get("content").ok_or(Refusal::Shape("a message"))?)
        }
        Some("reasoning" | "function_call" | "custom_tool_call" | "tool_search_call" | "compaction") => nothing_to_fetch(i, &["arguments", "input", NOTE]),
        // A command and its environment, which the run ran itself.
        Some("local_shell_call") => nothing_to_fetch(i, &["action", NOTE]),
        Some("function_call_output" | "custom_tool_call_output" | "local_shell_call_output") => {
            parts(i.get("output").ok_or(Refusal::Shape("a tool's output"))?)?;
            nothing_to_fetch(i, &["output", NOTE])
        }
        Some("additional_tools") => {
            known(i, &["type", "id", "role", "tools", NOTE])?;
            tools(i.get("tools").ok_or(Refusal::Shape("additional tools"))?)
        }
        Some("tool_search_output") => {
            tools(i.get("tools").ok_or(Refusal::Shape("additional tools"))?)?;
            nothing_to_fetch(i, &["tools", NOTE])
        }
        Some("item_reference") => Err(Refusal::Stored(Name::new("item_reference"))),
        Some(other) => Err(Refusal::Content(Name::new(other))),
        None => Err(Refusal::Shape("an input item")),
    }
}

fn parts(v: &Value) -> Checked {
    if v.is_string() {
        return Ok(());
    }
    list(v, "content")?.iter().try_for_each(|p| part(object(p, "a content part")?))
}

fn part(p: &Object) -> Checked {
    match kind(p, "a content part")? {
        Some("input_text" | "output_text" | "refusal" | "summary_text") => {}
        Some("input_image") => {
            if p.contains_key("file_id") {
                return Err(Refusal::Stored(Name::new("file_id")));
            }
            inline_image(p.get("image_url").ok_or(Refusal::Shape("an image"))?)?;
        }
        Some("input_file") if p.contains_key("file_data") => {}
        Some("input_file") if p.contains_key("file_url") => return Err(Refusal::ByUrl),
        Some("input_file") => return Err(Refusal::Stored(Name::new("file_id"))),
        Some(other) => return Err(Refusal::Content(Name::new(other))),
        None => return Err(Refusal::Shape("a content part")),
    }
    nothing_to_fetch(p, &[])
}

fn tools(v: &Value) -> Checked {
    list(v, "tools")?.iter().try_for_each(|t| tool(object(t, "a tool")?))
}

/// The tools the run itself runs. A `namespace` is a list of them.
fn tool(t: &Object) -> Checked {
    match kind(t, "a tool")? {
        Some("function") => {
            known(t, &["type", "name", "description", "parameters", "strict", "defer_loading", "output_schema"])?;
            nothing_to_fetch(t, &["parameters", "output_schema"])
        }
        Some("custom") => {
            known(t, &["type", "name", "description", "format", "defer_loading"])?;
            nothing_to_fetch(t, &["format"])
        }
        Some("namespace") => {
            known(t, &["type", "name", "description", "tools"])?;
            tools(t.get("tools").ok_or(Refusal::Shape("a tool"))?)
        }
        Some("local_shell" | "apply_patch") => known(t, &["type"]),
        // OpenAI runs this search itself unless it says the client does.
        Some("tool_search") if t.get("execution").is_some_and(|e| e == "client") => {
            known(t, &["type", "execution", "description", "parameters"])?;
            nothing_to_fetch(t, &["parameters"])
        }
        Some("mcp") => Err(Refusal::McpServers),
        Some(other) => Err(Refusal::ServerTool(Name::new(other))),
        None => Err(Refusal::Shape("a tool")),
    }
}
