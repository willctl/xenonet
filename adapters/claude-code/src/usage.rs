//! Claude plan usage, as Anthropic answers the way Claude Code's /usage
//! asks (GET api.anthropic.com/api/oauth/usage with Claude Code's own
//! sign-in), and as Claude desktop's samples have it: the sign-in a
//! credentials text holds, the request, the windows an answer gives, and
//! why there's no reading (no sign-in, an expired one, a pause Anthropic
//! asked for, a refusal, another status).

use async_trait::async_trait;
use serde_json::{json, Map, Value};
use std::path::Path;
use std::time::Duration;
use xenonet_adapter::plan_usage::PlanUsage;
use xenonet_adapter::reader::VendorCheck;
use xenonet_os::{fx, net};
use xenonet_sources::lines::opt_prop;
use xenonet_text::json::{self, number};
use xenonet_text::text::{display, to_number, truthy};
use xenonet_text::time::parse_iso;

/// Where usage is asked, and the beta its answer is under.
const USAGE_URL: &str = "https://api.anthropic.com/api/oauth/usage";
const USAGE_BETA: &str = "oauth-2025-04-20";
/// The keychain item Claude Code keeps its sign-in in, on macOS.
const KEYCHAIN_SERVICE: &str = "Claude Code-credentials";
/// How long to leave Anthropic when it asks for a pause without saying.
const PAUSE_MS: f64 = 15.0 * 60e3;

/// Anthropic's answer, and Claude desktop's own samples.
pub struct Anthropic;

#[async_trait]
impl PlanUsage for Anthropic {
    fn every_ms(&self) -> f64 {
        5.0 * 60e3
    }

    async fn ask(&self, vendor: &dyn VendorCheck, folder: Option<&str>, now: f64) -> Value {
        let cred = sign_in(folder).await;
        if let Some(problem) = sign_in_problem(cred.as_ref(), now) {
            return problem;
        }
        let token = cred.as_ref().and_then(|c| c.get("token")).and_then(Value::as_str).unwrap_or_default().to_string();
        ask_at(USAGE_URL, &token, vendor, now).await
    }

    fn samples(&self, vendor: &dyn VendorCheck, dir: &str) -> Result<Value, String> {
        let text = match std::fs::read_to_string(Path::new(dir).join("plan-usage-history.json")) {
            Ok(t) => t,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Value::Null),
            Err(e) => return Err(e.to_string()),
        };
        let raw = json::parse(&text).map_err(|e| e.to_string())?;
        let version = desktop_version(Some(&raw));
        let checked = vendor.check("anthropic/claude-desktop/plan-usage", raw.clone(), version.as_deref(), None);
        desktop_samples(Some(&raw), checked.as_ref()).map_err(|e| match e {
            DesktopError::Plain(m) | DesktopError::Type(m) => m,
        })
    }
}

/// Claude Code's sign-in, { token, expiresAt }: the keychain's on a Mac,
/// else its credentials file. Read for each request, and never kept.
async fn sign_in(folder: Option<&str>) -> Option<Value> {
    let mut texts: Vec<Option<String>> = Vec::new();
    // The keychain entry is the default folder's; a folder she named has
    // its own, which is not read, so a token there is its file's alone.
    if cfg!(target_os = "macos") && folder.is_none() {
        let args = ["find-generic-password", "-s", KEYCHAIN_SERVICE, "-w"].map(str::to_string);
        let out = fx::exec_file("security", &args, 5000, fx::RunOptions::default()).await;
        texts.push(out.ok().then_some(out.stdout));
    }
    let dir = folder
        .map(str::to_string)
        .or_else(|| std::env::var("CLAUDE_CONFIG_DIR").ok())
        .unwrap_or_else(|| Path::new(&std::env::var("HOME").unwrap_or_default()).join(".claude").to_string_lossy().into_owned());
    texts.push(std::fs::read_to_string(Path::new(&dir).join(".credentials.json")).ok());
    let (token, expires) = texts.into_iter().flatten().find_map(|t| token_of(Some(&t)))?;
    Some(json!({ "token": token, "expiresAt": expires.map_or(Value::Null, number) }))
}

/// One reading, asked of `url` with this token.
async fn ask_at(url: &str, token: &str, vendor: &dyn VendorCheck, now: f64) -> Value {
    let headers = vec![
        ("authorization".to_string(), format!("Bearer {token}")),
        ("anthropic-beta".to_string(), USAGE_BETA.to_string()),
        ("content-type".to_string(), "application/json".to_string()),
        ("user-agent".to_string(), format!("xenonet/{}", env!("CARGO_PKG_VERSION"))),
    ];
    let res = match net::fetch("GET", url, &headers, None, Duration::from_secs(8)).await {
        Ok(r) => r,
        Err(e) => {
            let name = if e.contains("timeout") { json!("TimeoutError") } else { json!("TypeError") };
            return unreachable(Some(&name), Some(&json!(e)));
        }
    };
    let pause = if res.status == 429 || res.status == 403 { res.header("retry-after").map(|h| json!(h)) } else { None };
    if let Some(p) = status_problem(Some(&json!(res.status)), res.ok(), pause.as_ref()) {
        return p;
    }
    let body = json::parse(&res.text()).ok();
    if body.is_none() {
        vendor.unparsable("anthropic/oauth/usage", None);
    }
    let body = body.and_then(|b| vendor.check("anthropic/oauth/usage", b, None, None));
    reading(body.as_ref(), now)
}

/// Claude Code's sign-in in a credentials text (the keychain item's or
/// .credentials.json's): its token and when it expires. Other tokens the
/// same text holds (MCP servers') are left alone.
pub fn token_of(text: Option<&str>) -> Option<(String, Option<f64>)> {
    let v = json::parse(text.unwrap_or("null")).ok()?;
    let oauth = opt_prop(Some(&v), "claudeAiOauth");
    let token = opt_prop(oauth, "accessToken").and_then(Value::as_str).filter(|t| !t.is_empty())?;
    // Number(expiresAt) || null: none said, or none that's a time.
    let expires = to_number(opt_prop(oauth, "expiresAt"));
    Some((token.to_string(), (expires != 0.0 && !expires.is_nan()).then_some(expires)))
}

/// A window's use in percent and when it resets: (null, null) when it
/// says no number.
fn window(w: Option<&Value>) -> (Value, Value) {
    let pct = to_number(opt_prop(w, "utilization"));
    if !pct.is_finite() {
        return (Value::Null, Value::Null);
    }
    let resets = opt_prop(w, "resets_at");
    let at = if let Some(resets) = resets.filter(|r| truthy(Some(r))) {
        // Date.parse(String(resets_at)).
        parse_iso(&display(resets)).unwrap_or(f64::NAN)
    } else {
        f64::NAN
    };
    (number(pct), if at.is_finite() { number(at) } else { Value::Null })
}

/// The windows XenoNet shows, as percentages, with when each resets: {
/// fiveHour, sevenDay, resets: { fiveHour, sevenDay }, observedAt, source },
/// or None when the answer has neither.
pub fn parse_usage(body: Option<&Value>, now: f64) -> Option<Value> {
    let (five, five_at) = window(opt_prop(body, "five_hour"));
    let (seven, seven_at) = window(opt_prop(body, "seven_day"));
    if five.is_null() && seven.is_null() {
        return None;
    }
    Some(json!({ "fiveHour": five, "sevenDay": seven, "resets": { "fiveHour": five_at, "sevenDay": seven_at }, "observedAt": number(now), "source": "anthropic" }))
}

fn reason(text: &str) -> Value {
    json!({ "reason": text })
}

/// Why a sign-in can't be used now ({ reason }), or None when it can: none
/// found, or one that has expired (Claude Code refreshes it on its next
/// request; XenoNet never does).
pub fn sign_in_problem(cred: Option<&Value>, now: f64) -> Option<Value> {
    if !truthy(cred) {
        return Some(reason("no Claude Code sign-in found"));
    }
    let expires = opt_prop(cred, "expiresAt");
    if truthy(expires) && to_number(expires) <= now {
        return Some(reason("Claude Code's sign-in has expired; it refreshes on its next request"));
    }
    None
}

/// Why the request got no answer: `name` and `message` are the error's.
pub fn unreachable(name: Option<&Value>, message: Option<&Value>) -> Value {
    let why = if name.and_then(Value::as_str) == Some("TimeoutError") { "timed out".to_string() } else { message.map_or_else(|| "undefined".to_string(), display) };
    reason(&format!("couldn't reach Anthropic ({why})"))
}

/// What an answer's status says, before its body: a pause Anthropic asked
/// for (429, 403), with how long (its retry-after, else 15 minutes); a
/// refused sign-in (401); another status that isn't a success. None to read
/// the body.
pub fn status_problem(status: Option<&Value>, ok: bool, retry_after: Option<&Value>) -> Option<Value> {
    let code = status.and_then(Value::as_f64);
    let shown = status.map_or_else(|| "undefined".to_string(), display);
    if code == Some(429.0) || code == Some(403.0) {
        let after = to_number(retry_after);
        let wait = if after.is_finite() && after > 0.0 { after * 1000.0 } else { PAUSE_MS };
        return Some(json!({ "reason": format!("Anthropic asked to wait ({shown})"), "retryAfterMs": number(wait) }));
    }
    if code == Some(401.0) {
        return Some(reason("Claude Code's sign-in was refused; it refreshes on its next request"));
    }
    if !ok {
        return Some(reason(&format!("Anthropic answered {shown}")));
    }
    None
}

/// A reading from an answer's body (as its schema let it through): {
/// usage }, or { reason } when it has no windows.
pub fn reading(body: Option<&Value>, now: f64) -> Value {
    match parse_usage(body, now) {
        Some(u) => json!({ "usage": u }),
        None => reason("Anthropic's answer had no usage windows"),
    }
}

/// The version a desktop file says its format is, which picks the schema.
pub fn desktop_version(raw: Option<&Value>) -> Option<String> {
    opt_prop(raw, "version").filter(|v| !v.is_null()).map(display)
}

/// Why a desktop file's samples can't be read: a file with nothing to read
/// (`Plain`), or one JS would have thrown a TypeError on (`Type`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DesktopError {
    Plain(String),
    Type(String),
}

/// The samples in Claude desktop's plan-usage-history.json ({t, u: {fh,
/// sd}}: five-hour and seven-day percentages; undocumented), as XenoNet's
/// samples, those without usage left out. `raw` is the file as parsed,
/// `checked` what its schema let through; a file with nothing to read (not
/// an object, or samples of another sort) is an error, so the samples there
/// were are kept.
pub fn desktop_samples(raw: Option<&Value>, checked: Option<&Value>) -> Result<Value, DesktopError> {
    let none = || DesktopError::Plain("plan-usage-history.json has no samples XenoNet can read".into());
    if !truthy(checked) {
        return Err(none());
    }
    let raw_samples = match raw {
        None => return Err(DesktopError::Type("Cannot read properties of undefined (reading 'samples')".into())),
        Some(Value::Null) => return Err(DesktopError::Type("Cannot read properties of null (reading 'samples')".into())),
        r => opt_prop(r, "samples"),
    };
    let samples = opt_prop(checked, "samples");
    if raw_samples.is_some() && samples.is_none() {
        return Err(none());
    }
    let list = match samples {
        None | Some(Value::Null) => &[][..],
        Some(Value::Array(a)) => a,
        Some(_) => return Err(DesktopError::Type("(d.samples ?? []).filter is not a function".into())),
    };
    let mut out = Vec::new();
    for x in list {
        let u = match x {
            Value::Null => return Err(DesktopError::Type("Cannot read properties of null (reading 'u')".into())),
            x => opt_prop(Some(x), "u"),
        };
        if !truthy(u) {
            continue;
        }
        let pct = |k: &str| opt_prop(u, k).filter(|v| !v.is_null()).cloned().unwrap_or(Value::Null);
        let mut m = Map::new();
        // A sample without a time keeps none (JS's would hold undefined).
        if let Some(t) = opt_prop(Some(x), "t") {
            m.insert("ts".into(), t.clone());
        }
        m.insert("fiveHour".into(), pct("fh"));
        m.insert("sevenDay".into(), pct("sd"));
        m.insert("resets".into(), Value::Null);
        m.insert("source".into(), Value::String("claude-desktop".into()));
        out.push(Value::Object(m));
    }
    Ok(Value::Array(out))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sign_ins() {
        let creds = r#"{"mcpOAuth":{"s":{"accessToken":"mcp"}},"claudeAiOauth":{"accessToken":"claude-token","expiresAt":1800000000000}}"#;
        assert_eq!(token_of(Some(creds)), Some(("claude-token".into(), Some(1.8e12))));
        assert_eq!(token_of(Some(r#"{"claudeAiOauth":{"accessToken":"t","expiresAt":"soon"}}"#)), Some(("t".into(), None)));
        assert_eq!(token_of(Some("not json")), None);
        assert_eq!(token_of(None), None);
        assert_eq!(token_of(Some(r#"{"claudeAiOauth":{"accessToken":""}}"#)), None);
        assert_eq!(sign_in_problem(None, 0.0).unwrap()["reason"], "no Claude Code sign-in found");
        assert!(sign_in_problem(Some(&json!({ "token": "t", "expiresAt": 5 })), 10.0).unwrap()["reason"].as_str().unwrap().contains("expired"));
        assert_eq!(sign_in_problem(Some(&json!({ "token": "t", "expiresAt": null })), 10.0), None);
    }

    #[test]
    fn answers() {
        let now = 1_800_000_000_000.0;
        let u = parse_usage(
            Some(&json!({ "five_hour": { "utilization": 10, "resets_at": "2026-10-03T14:00:00+00:00" }, "seven_day": { "utilization": 6.5, "resets_at": null } })),
            now,
        )
        .unwrap();
        assert_eq!(u["fiveHour"], 10);
        assert_eq!(u["sevenDay"], 6.5);
        assert_eq!(u["resets"]["fiveHour"].as_f64(), parse_iso("2026-10-03T14:00:00Z"));
        assert_eq!(u["resets"]["sevenDay"], Value::Null);
        assert_eq!(parse_usage(Some(&json!({ "extra_usage": {} })), now), None);
        assert_eq!(parse_usage(Some(&json!({ "five_hour": { "utilization": null } })), now).unwrap()["fiveHour"], 0);
        assert_eq!(status_problem(Some(&json!(429)), false, Some(&json!("120"))).unwrap()["retryAfterMs"], 120000);
        assert_eq!(status_problem(Some(&json!(403)), false, None).unwrap()["retryAfterMs"], 900000);
        assert!(status_problem(Some(&json!(401)), false, None).unwrap()["reason"].as_str().unwrap().contains("refused"));
        assert_eq!(status_problem(Some(&json!(500)), false, None).unwrap()["reason"], "Anthropic answered 500");
        assert_eq!(status_problem(Some(&json!(200)), true, None), None);
        assert_eq!(unreachable(Some(&json!("TimeoutError")), None)["reason"], "couldn't reach Anthropic (timed out)");
        assert_eq!(unreachable(Some(&json!("Error")), Some(&json!("getaddrinfo ENOTFOUND")))["reason"], "couldn't reach Anthropic (getaddrinfo ENOTFOUND)");
    }

    #[test]
    fn desktop() {
        let raw = json!({ "version": 2, "samples": [{ "t": 5, "u": { "fh": 14, "sd": 7 } }, { "t": 6 }] });
        assert_eq!(desktop_version(Some(&raw)).as_deref(), Some("2"));
        assert_eq!(desktop_samples(Some(&raw), Some(&raw)).unwrap(), json!([{ "ts": 5, "fiveHour": 14, "sevenDay": 7, "resets": null, "source": "claude-desktop" }]));
        assert!(matches!(desktop_samples(Some(&Value::Null), None), Err(DesktopError::Plain(_))));
        assert!(matches!(desktop_samples(Some(&json!({ "samples": 1 })), Some(&json!({}))), Err(DesktopError::Plain(_))));
        assert_eq!(desktop_samples(Some(&json!({})), Some(&json!({}))).unwrap(), json!([]));
    }

    // One request's answer, by a server on this machine: what it was asked,
    // and what the reading came to.
    fn asked(answer: &'static str) -> (String, Value) {
        use std::io::{Read, Write};
        let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/api/oauth/usage", server.local_addr().unwrap());
        let heard = std::thread::spawn(move || {
            let (mut c, _) = server.accept().unwrap();
            let mut got = Vec::new();
            let mut buf = [0; 1024];
            while !got.ends_with(b"\r\n\r\n") {
                let n = c.read(&mut buf).unwrap();
                assert!(n > 0, "the request ended early");
                got.extend_from_slice(&buf[..n]);
            }
            c.write_all(answer.as_bytes()).unwrap();
            String::from_utf8(got).unwrap().to_lowercase()
        });
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        let r = rt.block_on(ask_at(&url, "a-made-up-token", &xenonet_adapter::reader::Unchecked, 1000.0));
        (heard.join().unwrap(), r)
    }

    #[test]
    fn asks_as_claude_code_does_and_reads_what_comes_back() {
        let (heard, r) = asked("HTTP/1.1 200 OK\r\nconnection: close\r\ncontent-length: 34\r\n\r\n{\"five_hour\":{\"utilization\":12.5}}");
        assert!(heard.starts_with("get /api/oauth/usage http/1.1\r\n"), "{heard}");
        for header in ["authorization: bearer a-made-up-token\r\n", "anthropic-beta: oauth-2025-04-20\r\n", "user-agent: xenonet/"] {
            assert!(heard.contains(header), "{header:?} in {heard}");
        }
        assert_eq!((&r["usage"]["fiveHour"], &r["usage"]["observedAt"]), (&json!(12.5), &json!(1000)));
        let (_, r) = asked("HTTP/1.1 429 Too Many Requests\r\nretry-after: 60\r\nconnection: close\r\ncontent-length: 0\r\n\r\n");
        assert_eq!(r, json!({ "reason": "Anthropic asked to wait (429)", "retryAfterMs": 60000 }));
    }
}
