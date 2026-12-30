//! One local display preference. Never change stored times or infer the zone
//! of a date-only value or a journal heading without an offset.
use crate::window::win;
use js_sys::{Array, Date, Function, Intl::DateTimeFormat, Object, Reflect};
use std::cell::RefCell;
use wasm_bindgen::{JsCast, JsValue};

const KEY: &str = "xenolith-time-zone";
fn property(obj: &JsValue, key: &str) -> Option<JsValue> {
    Reflect::get(obj, &key.into()).ok()
}
fn intl(name: &str) -> Option<Function> {
    property(&property(&win(), "Intl")?, name)?.dyn_into().ok()
}
fn formatter(zone: &str) -> Option<DateTimeFormat> {
    if !zone.is_empty() && (!zone.bytes().all(|c| c.is_ascii_alphanumeric() || b"_+-/".contains(&c)) || !zone.as_bytes()[0].is_ascii_alphabetic()) {
        return None;
    }
    let opts = Object::new();
    for (key, val) in [
        ("year", "numeric"),
        ("month", "2-digit"),
        ("day", "2-digit"),
        ("hour", "2-digit"),
        ("minute", "2-digit"),
        ("second", "2-digit"),
        ("hourCycle", "h23"),
        ("timeZoneName", "short"),
        ("timeZone", zone),
    ] {
        if !val.is_empty() {
            Reflect::set(&opts, &key.into(), &val.into()).ok()?;
        }
    }
    let args = Array::of2(&"en-US".into(), &opts);
    // The constructor throws for unknown names, including stale preferences.
    Some(Reflect::construct(&intl("DateTimeFormat")?, &args).ok()?.unchecked_into())
}
fn resolved(fmt: &DateTimeFormat) -> Option<String> {
    property(&fmt.resolved_options(), "timeZone")?.as_string()
}
fn saved() -> Option<String> {
    win().local_storage().ok()??.get_item(KEY).ok()?
}
thread_local! {
    static FORMAT: RefCell<Option<DateTimeFormat>>=RefCell::new(saved().and_then(|name|formatter(&name)).or_else(||formatter("")));
}
pub fn name() -> String {
    FORMAT.with_borrow(|f| f.as_ref().and_then(resolved)).unwrap_or_else(|| "UTC".into())
}
pub fn choose(value: &str) -> Result<(), &'static str> {
    let fmt = formatter(value).ok_or("Choose an IANA time zone from the list.")?;
    let storage = win().local_storage().ok().flatten().ok_or("This window blocks local preferences.")?;
    if value.is_empty() { storage.remove_item(KEY) } else { storage.set_item(KEY, value) }.map_err(|_| "This window could not save the time zone.")?;
    FORMAT.replace(Some(fmt));
    Ok(())
}
pub fn options() -> Vec<String> {
    let list = intl("supportedValuesOf").and_then(|f| f.call1(&JsValue::UNDEFINED, &"timeZone".into()).ok());
    let mut zones = vec!["UTC".to_owned()];
    if let Some(items) = list {
        zones.extend(Array::from(&items).iter().filter_map(|v| v.as_string()))
    }
    zones
}
pub fn preferred() -> Option<String> {
    saved().filter(|z| formatter(z).is_some())
}
pub fn local(text: &str) -> Option<String> {
    let suffix = text.get(16..)?;
    if !text.contains('T') || !(suffix.ends_with('Z') || suffix.contains(['+', '-'])) {
        return None;
    }
    let date = Date::new(&text.into());
    if !date.get_time().is_finite() {
        return None;
    }
    FORMAT.with_borrow(|fmt| {
        let mut values = std::collections::HashMap::new();
        for part in fmt.as_ref()?.format_to_parts(&date).iter() {
            let key = property(&part, "type")?.as_string()?;
            if key != "literal" {
                values.insert(key, property(&part, "value")?.as_string()?);
            }
        }
        Some(format!(
            "{}-{}-{}T{}:{}:{} {}",
            values.get("year")?,
            values.get("month")?,
            values.get("day")?,
            values.get("hour")?,
            values.get("minute")?,
            values.get("second")?,
            values.get("timeZoneName")?
        ))
    })
}
