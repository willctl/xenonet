//! What both providers' rules share: reading a value's parts, and the look
//! for anything the provider would fetch, wherever it is.

use crate::refusal::{Name, Refusal};
use serde_json::{Map, Value};

pub(crate) type Checked = Result<(), Refusal>;
pub(crate) type Object = Map<String, Value>;

pub(crate) fn object<'a>(v: &'a Value, what: &'static str) -> Result<&'a Object, Refusal> {
    v.as_object().ok_or(Refusal::Shape(what))
}

pub(crate) fn list<'a>(v: &'a Value, what: &'static str) -> Result<&'a Vec<Value>, Refusal> {
    v.as_array().ok_or(Refusal::Shape(what))
}

/// An object's `type`: none, or a string. Anything else is no shape at all.
pub(crate) fn kind<'a>(o: &'a Object, what: &'static str) -> Result<Option<&'a str>, Refusal> {
    match o.get("type") {
        None => Ok(None),
        Some(Value::String(s)) => Ok(Some(s)),
        Some(_) => Err(Refusal::Shape(what)),
    }
}

pub(crate) fn known(o: &Object, keys: &[&str]) -> Checked {
    match o.keys().find(|k| !keys.contains(&k.as_str())) {
        None => Ok(()),
        Some(k) if k == "mcp_servers" => Err(Refusal::McpServers),
        Some(k) => Err(Refusal::Field(Name::new(k))),
    }
}

/// An object the provider documents: nothing in it to fetch, and no field
/// that isn't on its list. `opaque` is as below.
pub(crate) fn only(o: &Object, keys: &[&str], opaque: &[&str]) -> Checked {
    nothing_to_fetch(o, opaque)?;
    known(o, keys)
}

/// Looks through a whole object for what would have the provider fetch
/// something or take something it keeps, whatever holds it. `opaque` names
/// the object's own keys the provider hands on as they are (a tool call's
/// input, a schema): a run's `{"url": …}` there is only text to a model.
pub(crate) fn nothing_to_fetch(o: &Object, opaque: &[&str]) -> Checked {
    for (k, v) in o {
        if opaque.contains(&k.as_str()) {
            continue;
        }
        match k.as_str() {
            "mcp_servers" => return Err(Refusal::McpServers),
            "url" | "file_url" | "server_url" | "connector_id" => return Err(Refusal::ByUrl),
            "file_id" => return Err(Refusal::Stored(Name::new(k))),
            "image_url" => inline_image(v)?,
            "type" if v == "url" => return Err(Refusal::ByUrl),
            "type" if v == "file" => return Err(Refusal::Stored(Name::new("file"))),
            _ => {}
        }
        within(v)?;
    }
    Ok(())
}

/// The same for a value of any shape.
pub(crate) fn within(v: &Value) -> Checked {
    match v {
        Value::Object(o) => nothing_to_fetch(o, &[]),
        Value::Array(a) => a.iter().try_for_each(within),
        _ => Ok(()),
    }
}

/// An image given as an address must hold the image itself.
pub(crate) fn inline_image(v: &Value) -> Checked {
    if v.as_str().is_some_and(|s| s.starts_with("data:image/")) {
        Ok(())
    } else {
        Err(Refusal::ByUrl)
    }
}
