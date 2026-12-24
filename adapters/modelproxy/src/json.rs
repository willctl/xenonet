//! JSON read strictly: a key given twice in one object is an error, at any
//! depth. Readers differ on which of the two counts, so what was checked
//! here might not be what the provider acts on.

use serde::de::{DeserializeSeed, Deserializer, Error as _, MapAccess, SeqAccess, Visitor};
use serde_json::{Map, Number, Value};
use std::cell::Cell;
use std::fmt;

/// The most values a body may hold. A small object is ten bytes of text and
/// some hundreds once read, so a body's size alone doesn't bound what a run
/// makes this process hold. A long session has some tens of thousands.
const MAX_VALUES: usize = 250_000;

/// Why a body couldn't be read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Unreadable {
    NotJson,
    RepeatedKey,
    TooMany,
}

/// What the visitor says of a repeated key, to tell it from bad JSON.
const REPEATED: &str = "xenonet: a key is given twice";
const TOO_MANY: &str = "xenonet: too many values";

pub(crate) fn read(body: &[u8]) -> Result<Value, Unreadable> {
    let mut de = serde_json::Deserializer::from_slice(body);
    let left = Cell::new(MAX_VALUES);
    let value = Strict { left: &left }.deserialize(&mut de).map_err(|e| match e.to_string() {
        s if s.starts_with(REPEATED) => Unreadable::RepeatedKey,
        s if s.starts_with(TOO_MANY) => Unreadable::TooMany,
        _ => Unreadable::NotJson,
    })?;
    // One document and nothing after it.
    de.end().map_err(|_| Unreadable::NotJson)?;
    Ok(value)
}

/// Reads one value, and those in it, while there are any left to read.
#[derive(Clone, Copy)]
struct Strict<'a> {
    left: &'a Cell<usize>,
}

impl<'de> DeserializeSeed<'de> for Strict<'_> {
    type Value = Value;
    fn deserialize<D: Deserializer<'de>>(self, d: D) -> Result<Value, D::Error> {
        self.left.set(self.left.get().checked_sub(1).ok_or_else(|| D::Error::custom(TOO_MANY))?);
        d.deserialize_any(self)
    }
}

impl<'de> Visitor<'de> for Strict<'_> {
    type Value = Value;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("JSON")
    }
    fn visit_bool<E>(self, v: bool) -> Result<Value, E> {
        Ok(Value::Bool(v))
    }
    fn visit_i64<E>(self, v: i64) -> Result<Value, E> {
        Ok(Value::Number(v.into()))
    }
    fn visit_u64<E>(self, v: u64) -> Result<Value, E> {
        Ok(Value::Number(v.into()))
    }
    fn visit_f64<E>(self, v: f64) -> Result<Value, E> {
        Ok(Number::from_f64(v).map_or(Value::Null, Value::Number))
    }
    fn visit_str<E>(self, v: &str) -> Result<Value, E> {
        Ok(Value::String(v.to_owned()))
    }
    fn visit_string<E>(self, v: String) -> Result<Value, E> {
        Ok(Value::String(v))
    }
    fn visit_unit<E>(self) -> Result<Value, E> {
        Ok(Value::Null)
    }
    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Value, A::Error> {
        let mut out = Vec::new();
        while let Some(v) = seq.next_element_seed(self)? {
            out.push(v);
        }
        Ok(Value::Array(out))
    }
    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Value, A::Error> {
        let mut out = Map::new();
        while let Some(key) = map.next_key::<String>()? {
            let v = map.next_value_seed(self)?;
            if out.insert(key, v).is_some() {
                return Err(A::Error::custom(REPEATED));
            }
        }
        Ok(Value::Object(out))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_plain_document_is_read_as_it_is() {
        let v = read(br#" {"a":[1,-2,1.5,true,null,"\u00e9"],"b":{"a":1}} "#).expect("read");
        assert_eq!(v, serde_json::json!({ "a": [1, -2, 1.5, true, null, "\u{e9}"], "b": { "a": 1 } }));
    }

    #[test]
    fn a_key_given_twice_is_refused_at_any_depth_and_however_it_is_spelled() {
        for body in [
            r#"{"a":1,"a":2}"#,
            r#"{"x":[{"y":{"a":1,"b":2,"a":1}}]}"#,
            // The same key, once with an escape.
            r#"{"mcp_servers":[],"mcp\u005fservers":[1]}"#,
        ] {
            assert_eq!(read(body.as_bytes()), Err(Unreadable::RepeatedKey), "{body}");
        }
    }

    #[test]
    fn what_readers_may_differ_on_is_refused() {
        let deep = "[".repeat(200) + &"]".repeat(200);
        for body in [
            "",
            "{",
            "{}{}",
            "{} x",
            "{'a':1}",
            "{a:1}",
            "{\"a\":1,}",
            "// c\n{}",
            "\u{feff}{}",
            "{\"a\":NaN}",
            "{\"a\":1e999}",
            "{\"a\":\"\\ud800\"}",
            "{\"a\":\"\n\"}",
            "{\"a\":01}",
            &deep,
        ] {
            assert_eq!(read(body.as_bytes()), Err(Unreadable::NotJson), "{body}");
        }
        assert_eq!(read(b"{\"a\":\"\xff\"}"), Err(Unreadable::NotJson));
        assert_eq!(read(b"\x1f\x8b\x08\x00"), Err(Unreadable::NotJson));
    }
}
