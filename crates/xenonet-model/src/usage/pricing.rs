//! What a call to a model cost at API prices on the day it was made: the
//! prices the providers published, with the date each took effect, in US
//! dollars per million tokens at the standard tier. Sessions run on a plan
//! (Claude Max, ChatGPT Pro…) cost the plan, not this; it's what the same
//! work would cost on the API.
//!
//! The prices are data, in `pricing.json`, with where each was read and
//! when. To change one, add a price with the day it began to its model (the
//! old one stays: a call is priced as of its day), or add the model, and
//! set the source's `checked` and the file's. Nothing here changes. The
//! tests hold the file to its own rules and to what the providers' pages
//! said when `node scripts/integrations.mjs probe` last read them
//! (`integrations/anthropic-api` and its neighbours).
//!
//! A model the file doesn't have has no price: a new model isn't its older
//! namesake (Opus 5.6 costs less than Opus 5, and GPT-5.4 pro twelve times
//! GPT-5.4), so only a dated or `-latest` name of a known one is taken for it.
//!
//! Not counted: batch (half price), data residency (1.1x), OpenAI's 12-hour
//! cache writes (twice the usual write) and ultrafast tier, which Codex's
//! records don't tell apart, and models without a published price
//! (codex-auto-review, gpt-5.3-codex-spark).

use crate::usage::TokenUsage;
use serde::Deserialize;
use std::collections::{BTreeMap, HashMap};
use std::sync::{Mutex, MutexGuard, OnceLock, PoisonError};
use xenonet_text::time::{now_ms, parse_iso};

const FILE: &str = include_str!("pricing.json");

/// The day the prices were last checked: the first `checked` in
/// `pricing.json`, which a test holds to be the file's own.
pub const PRICES_CHECKED: &str = first_checked(FILE);

// The ten characters of the date after the first `"checked": "`, read as it's
// compiled so it can be a constant.
#[expect(clippy::panic, reason = "a file without the date stops the build, not XenoNet")]
const fn first_checked(file: &'static str) -> &'static str {
    let (text, key) = (file.as_bytes(), b"\"checked\": \"");
    let mut at = 0;
    while at + key.len() + 10 <= text.len() {
        let mut same = 0;
        while same < key.len() && text[at + same] == key[same] {
            same += 1;
        }
        if same == key.len() {
            let (_, from) = text.split_at(at + key.len());
            let (date, _) = from.split_at(10);
            return match std::str::from_utf8(date) {
                Ok(d) => d,
                Err(_) => panic!("pricing.json's `checked` isn't a date"),
            };
        }
        at += 1;
    }
    panic!("pricing.json has no `checked`")
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Provider {
    Anthropic,
    OpenAi,
    Xai,
    Google,
}

impl Provider {
    pub fn as_str(self) -> &'static str {
        match self {
            Provider::Anthropic => "anthropic",
            Provider::OpenAi => "openai",
            Provider::Xai => "xai",
            Provider::Google => "google",
        }
    }
}

/// The rates for a whole call above `over` input tokens: from the day
/// `from` (or always) until the end of the day `until` (or for good).
/// `scale_cache` scales the cache rates; without it they scale as input.
#[derive(Clone, Debug, PartialEq)]
pub struct LongContext {
    pub over: f64,
    pub from: Option<&'static str>,
    pub until: Option<&'static str>,
    pub input: f64,
    pub output: f64,
    pub scale_cache: Option<f64>,
}

/// Anthropic's fast mode rates; cache rates scale with input.
#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Fast {
    pub input: f64,
    pub output: f64,
}

/// A price row: the models it's for (the first names the row), the day it
/// took effect (0 for one that has had no other), and its rates. A provider
/// with one cache-write price (OpenAI, from GPT-5.6) has it in `write5m`.
/// `priority` is how many times the standard rates OpenAI's priority tier
/// costs, where it has a price.
#[derive(Clone, Debug, PartialEq)]
pub struct Price {
    pub provider: Provider,
    pub ids: Vec<&'static str>,
    pub from: f64,
    pub input: f64,
    pub output: f64,
    pub write5m: Option<f64>,
    pub write1h: Option<f64>,
    pub read: f64,
    pub long_context: Option<LongContext>,
    pub fast: Option<Fast>,
    pub priority: Option<f64>,
}

// pricing.json as it's written. A field it doesn't know is a mistake in the
// file, so it's refused rather than passed over.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Table {
    #[serde(rename = "about")]
    _about: String,
    #[cfg_attr(not(test), expect(dead_code, reason = "PRICES_CHECKED is read from the file as it's compiled"))]
    checked: String,
    #[cfg_attr(not(test), expect(dead_code, reason = "for whoever reads the file, and its test"))]
    sources: BTreeMap<String, Source>,
    models: Vec<Model>,
}

/// Where a model's prices were read, and when. `dates` is the page that
/// says which day a price began.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
#[cfg_attr(not(test), expect(dead_code, reason = "for whoever reads the file, and its test"))]
struct Source {
    url: String,
    dates: Option<String>,
    checked: String,
    how: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Model {
    provider: Provider,
    ids: Vec<String>,
    #[cfg_attr(not(test), expect(dead_code, reason = "for whoever reads the file, and its test"))]
    source: String,
    /// The context window a Claude Code session of it has when nothing asks
    /// for more. The other apps' records say their own.
    window: Option<f64>,
    priority: Option<f64>,
    prices: Vec<Rates>,
}

/// One price: `write` is a single cache-write price, `write5m` and
/// `write1h` Anthropic's two.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Rates {
    from: Option<String>,
    input: f64,
    output: f64,
    read: f64,
    write: Option<f64>,
    write5m: Option<f64>,
    write1h: Option<f64>,
    long: Option<Long>,
    fast: Option<Fast>,
}

/// `LongContext` as it's written: `cache` is its `scale_cache`.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Long {
    over: f64,
    from: Option<String>,
    until: Option<String>,
    input: f64,
    output: f64,
    cache: Option<f64>,
}

fn table() -> &'static Table {
    static TABLE: OnceLock<Table> = OnceLock::new();
    TABLE.get_or_init(|| serde_json::from_str(FILE).expect("pricing.json, which a test reads"))
}

fn day(d: &str) -> f64 {
    parse_iso(&format!("{d}T00:00:00Z")).expect("a price row's day")
}

/// Every price row, in the file's order.
pub fn rows() -> &'static [Price] {
    static ROWS: OnceLock<Vec<Price>> = OnceLock::new();
    ROWS.get_or_init(|| {
        let long = |l: &'static Long| LongContext { over: l.over, from: l.from.as_deref(), until: l.until.as_deref(), input: l.input, output: l.output, scale_cache: l.cache };
        let of = |m: &'static Model| {
            m.prices.iter().map(move |p| Price {
                provider: m.provider,
                ids: m.ids.iter().map(String::as_str).collect(),
                from: p.from.as_deref().map_or(0.0, day),
                input: p.input,
                output: p.output,
                write5m: p.write5m.or(p.write),
                write1h: p.write1h,
                read: p.read,
                long_context: p.long.as_ref().map(long),
                fast: p.fast,
                priority: m.priority,
            })
        };
        table().models.iter().flat_map(of).collect()
    })
}

/// The context window a Claude Code session of a model has when nothing
/// asks for more, or None for a model the table has no window for.
/// `[1m]` asks for more, so it's the caller's to read.
pub fn default_window(model: &str) -> Option<f64> {
    let id = priced_id(model);
    table().models.iter().find(|m| m.ids.iter().any(|a| same_model(&id, a)))?.window
}

/// Whether a service tier is OpenAI's priority tier (Fast, in Codex).
pub fn priority_tier(tier: &str) -> bool {
    tier.eq_ignore_ascii_case("priority") || tier.eq_ignore_ascii_case("fast")
}

// [^\]]*\]$: a trailing [flag], such as [1m].
fn strip_flag(s: &str) -> &str {
    if !s.ends_with(']') {
        return s;
    }
    let body = &s[..s.len() - 1];
    match body.rfind(['[', ']']) {
        Some(i) if body.as_bytes()[i] == b'[' => &s[..i],
        _ => s,
    }
}

// ^(?:[a-z-]{2,8}\.)?(?:anthropic|openai|x-ai|xai|google)[./]: a provider, as
// Bedrock and OpenRouter write it, and Bedrock's region or `global` before
// it (us.anthropic.…, global.anthropic.…, us-gov.anthropic.…).
fn strip_provider(s: &str) -> &str {
    let after_provider = |t: &str| -> Option<usize> {
        let p = ["anthropic", "openai", "x-ai", "xai", "google"].into_iter().find(|p| t.starts_with(p))?;
        matches!(t.as_bytes().get(p.len()), Some(b'.' | b'/')).then_some(p.len() + 1)
    };
    if let Some((region, rest)) = s.split_once('.') {
        if (2..=8).contains(&region.len()) && region.bytes().all(|c| c.is_ascii_lowercase() || c == b'-') {
            if let Some(n) = after_provider(rest) {
                return &rest[n..];
            }
        }
    }
    after_provider(s).map_or(s, |n| &s[n..])
}

// -v\d+(?::\d+)?$: Bedrock's version, -v1:0.
fn strip_version(s: &str) -> &str {
    let digits_before = |t: &str| t.len() - t.trim_end_matches(|c: char| c.is_ascii_digit()).len();
    let mut end = s.len();
    let n = digits_before(&s[..end]);
    if n == 0 {
        return s;
    }
    end -= n;
    if s[..end].ends_with(':') {
        let m = digits_before(&s[..end - 1]);
        if m > 0 && s[..end - 1 - m].ends_with("-v") {
            return &s[..end - 1 - m - 2];
        }
    }
    if s[..end].ends_with("-v") {
        return &s[..end - 2];
    }
    s
}

/// A model id as the transcripts write it, plain: no provider or region
/// prefix (Bedrock's us.anthropic.…-v1:0, Vertex's …@date), no `[1m]` flag.
pub fn plain_model(model: &str) -> String {
    let s = model.to_lowercase();
    let s = strip_flag(&s);
    let s = strip_provider(s);
    let s = strip_version(s);
    // @(\d{8})$: Vertex's date, written as the API writes it.
    let b = s.as_bytes();
    if b.len() >= 9 && b[b.len() - 9] == b'@' && b[b.len() - 8..].iter().all(u8::is_ascii_digit) {
        return format!("{}-{}", &s[..s.len() - 9], &s[s.len() - 8..]);
    }
    s.to_string()
}

// The id prices are looked up by: the plain one, with a Claude version's dot
// (OpenRouter's claude-opus-4.5) written as Anthropic writes it.
fn priced_id(model: &str) -> String {
    let id = plain_model(model);
    if id.starts_with("claude-") {
        return id.replace('.', "-");
    }
    id
}

// Whether an id is a model the table has, `alt`: that id, or the name of one
// of its snapshots (-20250929, -2026-04-23) or of its newest (-latest).
// Anything else after it (-mini, -pro, -6) names another model.
fn same_model(id: &str, alt: &str) -> bool {
    let Some(rest) = id.strip_prefix(alt) else { return false };
    if rest.is_empty() || rest == "-latest" {
        return true;
    }
    let Some(date) = rest.strip_prefix('-') else { return false };
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|c| c.is_ascii_digit());
    match date.len() {
        8 => digits(date),
        10 => date.split('-').map(str::len).eq([4, 2, 2]) && date.split('-').all(digits),
        _ => false,
    }
}

// The rows of an id, oldest first. Worked out once per id, since the tailer
// prices a few models over and over; 500 ids at most, then it starts over.
// The caches below are plain data each call leaves whole, so a lock whose
// holder panicked is taken as it is (as xenonet-os's `sync` does).
fn locked<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

fn price_rows(id: &str) -> Option<&'static [usize]> {
    type Kept = Mutex<HashMap<String, Option<&'static [usize]>>>;
    static KEPT: OnceLock<Kept> = OnceLock::new();
    let kept = KEPT.get_or_init(Default::default);
    if let Some(v) = locked(kept).get(id) {
        return *v;
    }
    let found = rows().iter().find(|r| r.ids.iter().any(|alt| same_model(id, alt))).map(|r| rows_of(r.ids[0]));
    let mut kept = locked(kept);
    if kept.len() >= 500 {
        kept.clear();
    }
    kept.insert(id.to_string(), found);
    found
}

// A model's rows, oldest first, by its first id. Worked out once for each
// model the table has and kept for good: the ids a transcript names are
// anyone's, but the models they price to are the table's few dozen.
fn rows_of(key: &'static str) -> &'static [usize] {
    type Kept = Mutex<HashMap<&'static str, &'static [usize]>>;
    static KEPT: OnceLock<Kept> = OnceLock::new();
    let mut kept = locked(KEPT.get_or_init(Default::default));
    if let Some(v) = kept.get(key) {
        return v;
    }
    let all = rows();
    let mut idx: Vec<usize> = (0..all.len()).filter(|&i| all[i].ids[0] == key).collect();
    idx.sort_by(|&a, &b| all[a].from.total_cmp(&all[b].from));
    let v: &'static [usize] = Box::leak(idx.into_boxed_slice());
    kept.insert(key, v);
    v
}

/// The price row for a model on a day, or None when XenoNet doesn't know
/// one. `at` is when, in ms; None is now.
pub fn price_of(model: &str, at: Option<f64>) -> Option<&'static Price> {
    let id = priced_id(model);
    if id.is_empty() || id == "<synthetic>" {
        return None;
    }
    let idx = price_rows(&id)?;
    let all = rows();
    let at = at.unwrap_or_else(now_ms);
    let i = idx.iter().rev().find(|&&i| all[i].from <= at).unwrap_or(&idx[0]);
    Some(&all[*i])
}

/// What one call cost, in dollars, by kind of token.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Cost {
    pub input: f64,
    pub cache_read: f64,
    pub cache_write: f64,
    pub output: f64,
    pub total: f64,
}

/// What one call cost, or None for a model without a price. Its speed's
/// `fast` is Anthropic's fast mode, which a model without it runs at
/// standard speed and price; `priority` is OpenAI's priority tier, and a
/// call in it to a model with no priority price has none. A figure that's
/// None counts as 0.
pub fn cost_parts(model: &str, at: Option<f64>, u: &TokenUsage) -> Option<Cost> {
    if plain_model(model) == "<synthetic>" {
        return Some(Cost { input: 0.0, cache_read: 0.0, cache_write: 0.0, output: 0.0, total: 0.0 });
    }
    let p = price_of(model, at)?;
    let n = |v: Option<f64>| v.unwrap_or(0.0);
    let prompt = n(u.input) + n(u.cache_read) + n(u.cache_write_5m) + n(u.cache_write_1h);
    let l = p.long_context.as_ref();
    // As JS compares with a missing `at`: never inside a dated window.
    let after = |d: Option<&str>| d.is_none_or(|d| at.is_some_and(|at| at >= day(d)));
    let before = |d: Option<&str>| d.is_none_or(|d| at.is_some_and(|at| at < day(d) + 86_400e3));
    let long = l.filter(|l| prompt > l.over && after(l.from) && before(l.until));
    let (input, output) = long.map_or((p.input, p.output), |l| (l.input, l.output));
    let cache_scale = long.map_or(1.0, |l| l.scale_cache.unwrap_or(l.input / p.input));
    let mut scale = 1.0;
    if u.speed.fast {
        if let Some(f) = p.fast {
            scale = f.input / p.input;
        }
    }
    if u.speed.priority && p.provider == Provider::OpenAi {
        scale = p.priority?;
    }
    // Cache writes without a price of their own: Anthropic's are 1.25x input
    // (5 minutes) and 2x (an hour); the others' (OpenAI's before GPT-5.6,
    // xAI's, Google's) cost what input does.
    let anthropic = p.provider == Provider::Anthropic;
    let write5m = p.write5m.unwrap_or(if anthropic { p.input * 1.25 } else { p.input });
    let write1h = p.write1h.unwrap_or(if anthropic { p.input * 2.0 } else { write5m });
    let d = |v: Option<f64>, rate: f64| (n(v) * rate * scale) / 1e6;
    let input = d(u.input, input);
    let cache_read = d(u.cache_read, p.read * cache_scale);
    let cache_write = d(u.cache_write_5m, write5m * cache_scale) + d(u.cache_write_1h, write1h * cache_scale);
    let output = d(u.output, output);
    Some(Cost { input, cache_read, cache_write, output, total: input + cache_read + cache_write + output })
}

pub fn cost_of(model: &str, at: Option<f64>, u: &TokenUsage) -> Option<f64> {
    cost_parts(model, at, u).map(|c| c.total)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::usage::Speed;
    use serde_json::Value;

    #[test]
    fn ids_of_one_model_share_its_rows() {
        // Each id is looked up once, and those of one model share its rows:
        // a thousand made-up dates in a transcript keep one copy, not one each.
        let first = price_rows("claude-3-5-haiku-20000000").unwrap();
        for i in 0..1000 {
            assert!(std::ptr::eq(first, price_rows(&format!("claude-3-5-haiku-2000{i:04}")).unwrap()));
        }
    }

    #[test]
    fn plain_ids() {
        for (written, plain) in [
            ("us.anthropic.claude-opus-4-1-20250805-v1:0", "claude-opus-4-1-20250805"),
            ("global.anthropic.claude-opus-5-6", "claude-opus-5-6"),
            ("us-gov.anthropic.claude-sonnet-4-5-20250929-v1:0", "claude-sonnet-4-5-20250929"),
            ("anthropic/claude-sonnet-4-5", "claude-sonnet-4-5"),
            ("claude-opus-4-1@20250805", "claude-opus-4-1-20250805"),
            ("claude-opus-5-5[1m]", "claude-opus-5-5"),
            ("Claude-Opus-5-5", "claude-opus-5-5"),
            ("openai.gpt-5-v2", "gpt-5"),
            ("eu.openai/gpt-5", "gpt-5"),
            ("x-ai/grok-4.7", "grok-4.7"),
            ("anthropicx.claude", "anthropicx.claude"),
            ("a]b]", "a]b]"),
            ("x[a]b]", "x[a]b]"),
        ] {
            assert_eq!(plain_model(written), plain, "{written}");
        }
    }

    #[test]
    fn rows_by_day() {
        let p = price_of("claude-opus-4-1-20250805", Some(day("2026-01-01"))).unwrap();
        assert_eq!(p.ids[0], "claude-opus-4-1-20250805");
        let haiku = |d| price_of("claude-3-5-haiku", Some(day(d))).unwrap().input;
        assert_eq!((haiku("2024-11-10"), haiku("2025-01-01"), haiku("2020-01-01")), (1.0, 0.8, 1.0));
        // GPT-5.6 Sol's three months at a lower price, before and after.
        let sol = |d| price_of("gpt-5.6-sol", Some(day(d))).unwrap().input;
        assert_eq!((sol("2026-08-20"), sol("2026-08-21"), sol("2026-11-30")), (5.0, 4.0, 5.0));
        // Gemini's Flash models at half price until the end of 2026: 3.6
        // Flash from the day 3.7 Flash came out.
        let flash = |m: &str, d| price_of(m, Some(day(d))).unwrap().output;
        assert_eq!((flash("gemini-3.6-flash", "2026-08-12"), flash("gemini-3.6-flash", "2026-08-13")), (7.5, 3.75));
        for m in ["gemini-3.6-flash", "gemini-3.7-flash", "gemini-3.8-flash"] {
            assert_eq!((flash(m, "2026-12-31"), flash(m, "2027-01-01")), (3.75, 7.5), "{m}");
        }
        // Sonnet 5.5's cache reads were halved.
        let read = |d| price_of("claude-sonnet-5-5", Some(day(d))).unwrap().read;
        assert_eq!((read("2026-10-06"), read("2026-10-07")), (0.2, 0.1));
        assert!(price_of("<synthetic>", None).is_none());
    }

    #[test]
    fn a_model_the_table_doesnt_have_has_no_price() {
        for id in ["gpt-unknown", "claude-opus-5-9", "claude-opus-5-5-fast", "gpt-5.4-pro", "gpt-5.4-mini-high", "gpt-5-codex-mini", "grok-4.7-fast", "gpt-5-2026-1-1", ""] {
            assert!(price_of(id, None).is_none(), "{id}");
            assert!(default_window(id).is_none(), "{id}");
        }
        for (id, row) in [
            ("claude-haiku-4-5", "claude-haiku-4-5-20251001"),
            ("claude-sonnet-4-5-20260101", "claude-sonnet-4-5-20250929"),
            ("anthropic/claude-opus-4.5", "claude-opus-4-5-20251101"),
            ("gpt-5.5-2026-04-23", "gpt-5.5"),
            ("xai/grok-4.7-latest", "grok-4.7"),
            ("google/gemini-3.1-pro-preview", "gemini-3.1-pro-preview"),
        ] {
            assert_eq!(price_of(id, None).unwrap().ids[0], row, "{id}");
        }
    }

    #[test]
    fn windows() {
        let w = |m| default_window(m).unwrap();
        assert_eq!((w("claude-sonnet-4-5-20250929"), w("claude-opus-4-6"), w("claude-opus-4-7"), w("claude-haiku-5-5")), (200e3, 200e3, 1e6, 1e6));
        assert_eq!(default_window("gpt-6.2-sol"), None);
    }

    #[test]
    fn speeds_and_long_calls() {
        let at = Some(day("2026-12-22"));
        let million = |speed| TokenUsage { input: Some(1e6), cache_read: Some(1e6), output: Some(1e6), speed, ..Default::default() };
        let cost = |m: &str, speed| cost_of(m, at, &million(speed));
        assert_eq!(cost("claude-opus-5-6", Speed::STANDARD), Some(24.2));
        assert_eq!(cost("claude-opus-5-6", Speed::FAST), Some(48.4));
        assert_eq!(cost("claude-sonnet-5-6", Speed::FAST), cost("claude-sonnet-5-6", Speed::STANDARD));
        // A call over a model's threshold pays more for all of it.
        assert!((cost("claude-haiku-5-5", Speed::STANDARD).unwrap() - 3.05).abs() < 1e-9);
        assert!((cost("grok-4.7", Speed::STANDARD).unwrap() - 17.0).abs() < 1e-9);
        let short = TokenUsage { input: Some(100_000.0), ..Default::default() };
        assert!((cost_of("claude-haiku-5-5", at, &short).unwrap() - 0.01).abs() < 1e-12);
        // The priority tier, at the model's own rate, and with none.
        assert_eq!(cost("gpt-6.2-sol", Speed::PRIORITY), cost("gpt-6.2-sol", Speed::STANDARD).map(|c| c * 2.0));
        assert!(cost("gpt-5.4-nano", Speed::STANDARD).is_some() && cost("gpt-5.4-nano", Speed::PRIORITY).is_none());
    }

    #[test]
    fn the_file_keeps_its_own_rules() {
        let t = table();
        assert_eq!(t.checked, PRICES_CHECKED, "the first `checked` in pricing.json is the file's own");
        assert!(day(PRICES_CHECKED) > 0.0);
        let mut ids: Vec<&str> = Vec::new();
        for m in &t.models {
            let name = &m.ids[0];
            let s = t.sources.get(&m.source).unwrap_or_else(|| panic!("{name}'s source {} isn't in the file", m.source));
            assert!(s.url.starts_with("https://") && s.dates.as_ref().is_none_or(|d| d.starts_with("https://")) && !s.how.is_empty(), "{}", m.source);
            assert!(day(&s.checked) <= day(&t.checked), "{} was checked after the file", m.source);
            assert!(!m.prices.is_empty(), "{name} has no price");
            for id in &m.ids {
                assert_eq!(&priced_id(id), id, "{id} isn't written as it's looked up");
                assert!(!ids.contains(&id.as_str()), "{id} is there twice");
                ids.push(id);
            }
            // Only a model's first price can leave out when it began.
            let from: Vec<Option<&str>> = m.prices.iter().map(|p| p.from.as_deref()).collect();
            assert!(from.iter().skip(1).all(Option::is_some) && from.windows(2).all(|w| w[0] < w[1]), "{name}'s prices aren't in order: {from:?}");
            for p in &m.prices {
                assert!(p.input > 0.0 && p.output >= p.input && p.read > 0.0 && p.read <= p.input, "{name}: {}, {}, {}", p.input, p.output, p.read);
                assert!(p.write.is_none() || p.write5m.is_none() && p.write1h.is_none(), "{name} has one write price and two");
                assert_eq!(p.write5m.is_some(), m.provider == Provider::Anthropic, "{name}'s cache writes");
                if let Some(l) = &p.long {
                    assert!(l.over > 0.0 && l.input > p.input && l.output > p.output, "{name}'s long context");
                    assert!(l.from.as_ref().is_none_or(|d| day(d) > 0.0) && l.until.as_ref().is_none_or(|d| day(d) > 0.0));
                }
                assert!(p.fast.is_none_or(|f| f.input > p.input && f.output > p.output) && (p.fast.is_none() || m.provider == Provider::Anthropic), "{name}'s fast mode");
            }
            assert!(m.priority.is_none_or(|x| x > 1.0 && m.provider == Provider::OpenAi), "{name}'s priority tier");
        }
    }

    // The rates of a record's contract/prices.json, { model: { input, … } }.
    fn contract(record: &str) -> serde_json::Map<String, Value> {
        let file = format!("{}/../../integrations/{record}/contract/prices.json", env!("CARGO_MANIFEST_DIR"));
        let text = std::fs::read_to_string(&file).unwrap_or_else(|e| panic!("{file}: {e}"));
        match serde_json::from_str(&text).unwrap() {
            Value::Object(m) => m,
            v => panic!("{file} isn't an object: {v}"),
        }
    }

    // Each provider's published rates, as its probe last read them: a price
    // that moves there fails here until pricing.json has it.
    #[test]
    fn prices_are_what_the_providers_publish() {
        let at = Some(day(PRICES_CHECKED));
        for (record, provider, fewest) in
            [("anthropic-api", Provider::Anthropic, 20), ("openai-api", Provider::OpenAi, 20), ("xai-api", Provider::Xai, 4), ("google-api", Provider::Google, 6)]
        {
            let published = contract(record);
            assert!(published.len() >= fewest, "{record} has {} models", published.len());
            for (model, rates) in &published {
                let p = price_of(model, at).unwrap_or_else(|| panic!("{model} has a price at {record} and none in pricing.json"));
                assert_eq!(p.provider, provider, "{model}");
                let long = p.long_context.as_ref().filter(|l| l.until.is_none());
                let cache = long.map(|l| l.scale_cache.unwrap_or(l.input / p.input));
                for (name, rate) in rates.as_object().unwrap() {
                    let ours = match name.as_str() {
                        "input" => Some(p.input),
                        "output" => Some(p.output),
                        "read" => Some(p.read),
                        "write" | "write5m" => p.write5m,
                        "write1h" => p.write1h,
                        "fast_input" => p.fast.map(|f| f.input),
                        "fast_output" => p.fast.map(|f| f.output),
                        "priority_input" => p.priority.map(|x| x * p.input),
                        "priority_output" => p.priority.map(|x| x * p.output),
                        "priority_read" => p.priority.map(|x| x * p.read),
                        "long_over" => long.map(|l| l.over),
                        "long_input" => long.map(|l| l.input),
                        "long_output" => long.map(|l| l.output),
                        "long_read" => cache.map(|c| c * p.read),
                        "long_write" | "long_write5m" => p.write5m.zip(cache).map(|(w, c)| w * c),
                        "long_write1h" => p.write1h.zip(cache).map(|(w, c)| w * c),
                        n => panic!("{record} has a rate this test doesn't know: {n}"),
                    };
                    let rate = rate.as_f64().unwrap();
                    assert!(ours.is_some_and(|o| (o - rate).abs() <= rate * 0.005), "{model}'s {name} is {rate} at {record} and {ours:?} in pricing.json");
                }
            }
        }
    }

    // The models Codex offers, from its own list: each one a session can run
    // has a price.
    #[test]
    fn every_model_codex_offers_has_a_price() {
        let file = format!("{}/../../integrations/openai-api/contract/codex-models.json", env!("CARGO_MANIFEST_DIR"));
        let models: Vec<String> = serde_json::from_str(&std::fs::read_to_string(file).unwrap()).unwrap();
        assert!(models.len() > 5);
        for m in models {
            assert!(price_of(&m, None).is_some(), "Codex offers {m}, which has no price");
        }
    }
}
