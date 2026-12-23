//! Codex signing in with ChatGPT, in a cell (docs/design/confinement.md,
//! "Signing in with ChatGPT"): what `codex login --device-auth` prints, what
//! the `auth.json` it leaves holds, and which of Codex's words say the
//! session is gone. The session is a file Codex reads and rewrites in its own
//! home (it has no route for one through a descriptor or the environment),
//! so XenoNet keeps it as one line of JSON in the person's credential store
//! and hands it to one run at a time.
//!
//! Nothing here prints a token: the checks answer with the account and the
//! plan, and the redaction list is for text that is kept.

use base64::Engine as _;
use serde_json::Value;

/// Where a person goes to enter the code. Anything else in Codex's prompt is
/// refused: the link is the one thing the person is shown to open.
pub const DEVICE_LINK: &str = "https://auth.openai.com/codex/device";

/// The OAuth authority and client a session must come from: Codex's own
/// (`login/src/auth/manager.rs`, `CLIENT_ID`), at OpenAI's own issuer. A
/// session issued by anything else is never kept or handed to a run, since
/// its refresh would go to that authority.
pub const ISSUER: &str = "https://auth.openai.com";
pub const CLIENT_ID: &str = "app_EMoamEEZ73f0CkXaXp7hrann";

/// Where a token is revoked, at the same issuer (`REVOKE_TOKEN_URL`).
pub const REVOKE_URL: &str = "https://auth.openai.com/oauth/revoke";

/// What Codex's command calls itself to OpenAI: the `originator` header, and
/// the first word of its user agent.
pub const ORIGINATOR: &str = "codex_cli_rs";

/// How long Codex waits for the code to be entered, which is how long a
/// sign-in waits.
pub const DEVICE_MINUTES: u32 = 15;

/// The link and the one-time code of a device login.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DevicePrompt {
    pub link: String,
    pub code: String,
}

/// `text` without the terminal's colour codes (`ESC [ ... letter`).
pub fn without_ansi(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '\u{1b}' {
            out.push(c);
            continue;
        }
        if chars.peek() == Some(&'[') {
            chars.next();
            for n in chars.by_ref() {
                if n.is_ascii_alphabetic() {
                    break;
                }
            }
        }
    }
    out
}

/// What `codex login --device-auth` has printed so far: None while the link
/// and the code are not both there yet, the prompt once they are, or why it
/// is refused (a link that is not OpenAI's own, or a code that is not one).
/// Codex prints (0.171.0, and 0.180.0 the same), in colour, "1. Open this link in your browser and
/// sign in to your account", the link on the next line, then "2. Enter this
/// one-time code (expires in 15 minutes)" and the code on the next line.
pub fn device_prompt(printed: &str) -> Result<Option<DevicePrompt>, String> {
    let plain = without_ansi(printed);
    let lines: Vec<&str> = plain.lines().map(str::trim).collect();
    let after = |marker: &str| lines.iter().position(|l| l.contains(marker)).and_then(|i| lines.get(i + 1..)).and_then(|rest| rest.iter().find(|l| !l.is_empty()));
    let (Some(link), Some(code)) = (after("Open this link"), after("one-time code")) else { return Ok(None) };
    // The line is only complete when it ends: a half-printed one waits.
    let complete = |line: &str| plain.contains(&format!("{line}\n"));
    if !complete(link) || !complete(code) {
        return Ok(None);
    }
    if *link != DEVICE_LINK {
        return Err(format!("Codex printed a link that is not {DEVICE_LINK}, so it was not shown: nothing was signed in"));
    }
    let shaped = code.len() >= 4 && code.len() <= 24 && code.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') && code.chars().any(|c| c.is_ascii_alphanumeric());
    if !shaped {
        return Err("Codex printed a code that does not look like a one-time code, so it was not shown: nothing was signed in".into());
    }
    Ok(Some(DevicePrompt { link: (*link).to_owned(), code: (*code).to_owned() }))
}

/// Whether what Codex printed says device login is switched off for the
/// account (the code request was a 404): ChatGPT's "device code login"
/// security setting, which only the person can turn on.
pub fn device_not_enabled(printed: &str) -> bool {
    without_ansi(printed).to_lowercase().contains("device code login is not enabled")
}

/// What a kept session is, said without any token: the account it is for,
/// the user, the plan and when Codex last refreshed it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Session {
    pub account_id: String,
    pub user_id: String,
    /// Codex's own id of the login (`login_owner_id`), which a refresh keeps
    /// and another sign-in changes; None in a file from before it had one.
    pub login: Option<String>,
    /// As Codex names it (`plan_name`).
    pub plan: Option<String>,
    /// When Codex last refreshed the tokens, in ms since the epoch.
    pub last_refresh: Option<u64>,
}

impl Session {
    /// Whether two sessions are one login of one account and user: a
    /// read-back of another account's is never taken in its place. Both
    /// ids are always there (`check_session` refuses a session without
    /// either), so two sessions that name no one are not one login. Where
    /// both name their login, it is the same one: a second sign-in of the
    /// same person is not this one refreshed.
    pub fn same_login(&self, other: &Session) -> bool {
        if self.login.is_some() && other.login.is_some() && self.login != other.login {
            return false;
        }
        !self.account_id.is_empty() && !self.user_id.is_empty() && self.account_id == other.account_id && self.user_id == other.user_id
    }
}

/// A ChatGPT plan as Codex shows it, from the id a token's claims or a
/// limits reading give (`PlanType`, `protocol/src/auth.rs`): `prolite` is the
/// plan ChatGPT sells as Pro. A plan this doesn't know keeps its id.
pub fn plan_name(id: &str) -> String {
    match id.to_ascii_lowercase().as_str() {
        "free" => "Free",
        "go" => "Go",
        "plus" => "Plus",
        "prolite" => "Pro",
        "pro" => "Pro (More)",
        "promax" => "Pro (Max)",
        "team" => "Team",
        "self_serve_business_prolite" => "Self Serve Business ProLite",
        "self_serve_business_usage_based" => "Self Serve Business Usage Based",
        "business" => "Business",
        "ent26" | "enterprise" | "finserv" | "hc" | "hc_consumption" | "law" => "Enterprise",
        "enterprise_cbp_automation" => "Enterprise (Automation)",
        "enterprise_cbp_usage_based" => "Enterprise CBP Usage Based",
        "edu" | "education" => "Edu",
        "edu_plus" => "Edu Plus",
        "edu_pro" => "Edu Pro",
        "sci" => "Academic Researchers",
        "sci_plus" => "Academic Researchers Plus",
        _ => return id.to_owned(),
    }
    .to_owned()
}

/// The largest `auth.json` that is taken as one.
const MAX_BYTES: usize = 64 << 10;

fn claims_of(jwt: &str) -> Option<Value> {
    let mut parts = jwt.split('.');
    let (_header, payload, _sig) = (parts.next()?, parts.next()?, parts.next()?);
    if parts.next().is_some() {
        return None;
    }
    let bytes = base64::engine::general_purpose::URL_SAFE_NO_PAD.decode(payload.trim_end_matches('=')).ok()?;
    serde_json::from_slice::<Value>(&bytes).ok().filter(Value::is_object)
}

fn text<'a>(v: &'a Value, pointer: &str) -> Option<&'a str> {
    v.pointer(pointer).and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty())
}

/// A claim of a token's `https://api.openai.com/auth` object, as it is.
fn auth_claim(claims: &Value, key: &str) -> Option<String> {
    claims.pointer("/https:~1~1api.openai.com~1auth").and_then(|a| a.get(key)).and_then(Value::as_str).filter(|s| !s.is_empty() && s.trim() == *s).map(str::to_owned)
}

/// What `auth.json` is, or why it is not a ChatGPT session Codex would use:
/// `auth_mode` chatgpt, an access token and a refresh token that are not
/// empty, an id token whose claims parse, and an account. Returns the one
/// line it is kept as (the file is pretty-printed; the credential store
/// takes a line) and what it says of itself.
pub fn check_session(file: &str) -> Result<(String, Session), String> {
    if file.len() > MAX_BYTES {
        return Err("that is too large to be a Codex sign-in".into());
    }
    let v: Value = serde_json::from_str(file).map_err(|_| "that is not JSON".to_owned())?;
    if text(&v, "/auth_mode") != Some("chatgpt") {
        return Err("that is not a ChatGPT sign-in (its auth_mode is not chatgpt)".into());
    }
    if ["OPENAI_API_KEY", "personal_access_token", "agent_identity", "bedrock_api_key", "bedrock_access_keys"].iter().any(|k| v.get(k).is_some_and(|k| !k.is_null())) {
        return Err("that holds a key or another kind of sign-in beside the ChatGPT session".into());
    }
    // Codex keeps a second account's session in the same file. Only the first is
    // checked, kept and revoked here, so a file with another is refused.
    if v.get("other_sessions").is_some_and(|o| !o.is_null() && !o.as_array().is_some_and(Vec::is_empty)) {
        return Err("that holds another account's sign-in beside the ChatGPT session".into());
    }
    let (Some(_), Some(_)) = (text(&v, "/tokens/access_token"), text(&v, "/tokens/refresh_token")) else {
        return Err("the sign-in has no access token or no refresh token".into());
    };
    // Compared as they are, with no trimming: a value that differs by a space is another value.
    let raw = |p: &str| v.pointer(p).and_then(Value::as_str);
    if raw("/tokens/oauth_provenance/issuer") != Some(ISSUER) || raw("/tokens/oauth_provenance/client_id") != Some(CLIENT_ID) {
        return Err(format!("the sign-in was not issued by {ISSUER} to Codex's own client, so its refresh would go somewhere else"));
    }
    // Every field of the file was written by the cell, so what the cell says of itself is
    // not taken on its word: the account and the user come from the id token's claims, the
    // file's own account field and the access token's claims must say the same, and a
    // session that names no user is refused.
    let id = text(&v, "/tokens/id_token").ok_or("the sign-in has no id token")?;
    let claims = claims_of(id).ok_or("the sign-in's id token is not one Codex could read")?;
    let account_id = auth_claim(&claims, "chatgpt_account_id").ok_or("the sign-in's id token names no ChatGPT account")?;
    if raw("/tokens/account_id") != Some(account_id.as_str()) {
        return Err("the sign-in's account field is not the account its id token names".into());
    }
    let user_id = auth_claim(&claims, "chatgpt_user_id").or_else(|| auth_claim(&claims, "user_id")).ok_or("the sign-in's id token names no user")?;
    let access = claims_of(text(&v, "/tokens/access_token").unwrap_or_default()).ok_or("the sign-in's access token is not one Codex could read")?;
    if auth_claim(&access, "chatgpt_account_id").as_deref() != Some(account_id.as_str()) {
        return Err("the sign-in's access token does not name the account its id token names".into());
    }
    if let Some(theirs) = auth_claim(&access, "chatgpt_user_id").or_else(|| auth_claim(&access, "user_id")) {
        if theirs != user_id {
            return Err("the sign-in's access token names another user than its id token".into());
        }
    }
    let plan = auth_claim(&claims, "chatgpt_plan_type").map(|p| plan_name(&p));
    let login = raw("/tokens/login_owner_id").filter(|l| !l.is_empty()).map(str::to_owned);
    let last_refresh = text(&v, "/last_refresh").and_then(xenonet_text::time::parse_iso).filter(|ms| *ms >= 0.0).map(|ms| ms as u64);
    let line = serde_json::to_string(&v).map_err(|e| e.to_string())?;
    Ok((line, Session { account_id, user_id, login, plan, last_refresh }))
}

/// Every token in a session file, a second account's (`other_sessions`)
/// too, for text that is kept to have them taken out of it. Strings of 8 or
/// more characters only.
pub fn tokens_of(file: &str) -> Vec<String> {
    let Ok(v) = serde_json::from_str::<Value>(file) else { return Vec::new() };
    let others = v.get("other_sessions").and_then(Value::as_array).into_iter().flatten();
    std::iter::once(&v)
        .chain(others)
        .flat_map(|login| ["/tokens/id_token", "/tokens/access_token", "/tokens/refresh_token"].map(|p| login.pointer(p)))
        .filter_map(|t| t.and_then(Value::as_str))
        .filter(|t| t.len() >= 8)
        .map(str::to_owned)
        .collect()
}

/// A session file whose refresh is due by its age: `last_refresh` set back
/// by `days` from `now_ms`, in the form Codex writes it. Codex goes by it
/// only when the access token doesn't say when it ends; it refreshes one
/// that does in its last five minutes, or when OpenAI answers 401. For the
/// live test, which forces the refresh in memory, never in what is kept.
pub fn aged(file: &str, days: u32, now_ms: f64) -> Option<String> {
    let mut v: Value = serde_json::from_str(file).ok()?;
    let then = now_ms - f64::from(days) * 86_400_000.0;
    *v.get_mut("last_refresh")? = Value::String(xenonet_text::time::iso(then));
    serde_json::to_string(&v).ok()
}

/// Whether Codex's own words say its ChatGPT session can no longer be
/// refreshed: the refresh token expired, was used already (another copy
/// refreshed it), was revoked, or the account changed.
pub fn refresh_failed(message: &str) -> bool {
    let m = message.to_lowercase();
    m.contains("could not be refreshed") || m.contains("log out and sign in again") || m.contains("please sign in again")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn jwt(claims: &Value) -> String {
        let b = |v: &[u8]| base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(v);
        format!("{}.{}.{}", b(br#"{"alg":"none"}"#), b(claims.to_string().as_bytes()), b(b"made-up-signature"))
    }

    /// A made-up session as Codex writes it: pretty-printed, and without the
    /// login's own id, as a file from before Codex had one
    /// (`the_sign_in_codex_leaves_is_read_whole` has it).
    fn session_file(account: &str, user: &str, refresh: &str, last_refresh: &str) -> String {
        let id =
            jwt(&json!({ "email": "nova@example.test", "https://api.openai.com/auth": { "chatgpt_plan_type": "plus", "chatgpt_user_id": user, "chatgpt_account_id": account } }));
        let access = jwt(&json!({ "https://api.openai.com/auth": { "chatgpt_user_id": user, "chatgpt_account_id": account } }));
        serde_json::to_string_pretty(&json!({
            "auth_mode": "chatgpt",
            "OPENAI_API_KEY": null,
            "tokens": { "id_token": id, "access_token": access, "refresh_token": refresh, "oauth_provenance": { "issuer": ISSUER, "client_id": CLIENT_ID }, "account_id": account },
            "last_refresh": last_refresh,
        }))
        .expect("json")
    }

    /// What Codex 0.171.0 prints for `codex login --device-auth`, from
    /// `login/src/device_code_auth.rs` (`device_code_prompt`), colours and all.
    fn printed(link: &str, code: &str) -> String {
        format!(
            "\nWelcome to Codex [v\u{1b}[90m0.171.0\u{1b}[0m]\n\u{1b}[90mOpenAI's command-line coding agent\u{1b}[0m\n\nFollow these steps to sign in with ChatGPT using device code authorization:\n\n1. Open this link in your browser and sign in to your account\n   \u{1b}[94m{link}\u{1b}[0m\n\n2. Enter this one-time code \u{1b}[90m(expires in 15 minutes)\u{1b}[0m\n   \u{1b}[94m{code}\u{1b}[0m\n\n\u{1b}[90mContinue only if you started this login in Codex. If a website or another person gave you this code, cancel.\u{1b}[0m\n"
        )
    }

    #[test]
    fn the_prompt_of_0_171_0_gives_its_link_and_code_with_the_colours_taken_out() {
        let text = printed("https://auth.openai.com/codex/device", "ABCD-12345");
        assert_eq!(device_prompt(&text), Ok(Some(DevicePrompt { link: DEVICE_LINK.into(), code: "ABCD-12345".into() })));
        // The text is the golden one, so a change of Codex's words shows here.
        assert_eq!(text, include_str!("../tests/golden/device-prompt-0.171.0.txt").replace("{code}", "ABCD-12345"));
        assert_eq!(without_ansi("\u{1b}[94mhi\u{1b}[0m \u{1b}[1;31mthere\u{1b}[m"), "hi there");
    }

    #[test]
    fn a_prompt_that_is_not_all_there_yet_waits_and_a_half_printed_line_is_never_taken() {
        let full = printed("https://auth.openai.com/codex/device", "ABCD-12345");
        assert_eq!(device_prompt(""), Ok(None));
        let at = full.find("ABCD").expect("code") + 4;
        assert_eq!(device_prompt(&full[..at]), Ok(None), "the code's line has not ended");
        let link_half = full.find("codex/dev").expect("link");
        assert_eq!(device_prompt(&full[..link_half]), Ok(None));
        assert!(matches!(device_prompt(&full), Ok(Some(_))));
    }

    #[test]
    fn a_link_that_is_not_openais_is_refused_and_so_is_a_code_that_is_not_one() {
        for bad in [
            "https://auth.openai.com.evil.example/codex/device",
            "http://auth.openai.com/codex/device",
            "https://auth.openai.com/codex/device?next=https://evil.example",
            "https://evil.example/codex/device",
        ] {
            let why = device_prompt(&printed(bad, "ABCD-12345")).expect_err(bad);
            assert!(why.contains(DEVICE_LINK) && why.contains("not shown"), "{bad}: {why}");
        }
        for bad in ["rm -rf /", "AB", "ABCD 12345", "<script>"] {
            assert!(device_prompt(&printed(DEVICE_LINK, bad)).is_err(), "{bad}");
        }
    }

    #[test]
    fn a_404_for_the_code_is_the_security_setting_and_nothing_else_is() {
        assert!(device_not_enabled("Error logging in with device code: device code login is not enabled for this Codex server. Use the browser login or verify the server URL.\n"));
        assert!(!device_not_enabled("Error logging in with device code: device code request failed with status 500"));
        assert!(!device_not_enabled(""));
    }

    #[test]
    fn a_chatgpt_session_is_checked_and_kept_as_one_line_and_said_without_a_token() {
        let file = session_file("acct-made-up-1", "user-made-up-1", "made-up-refresh-token-0123", "2026-11-30T09:15:00.123456789Z");
        assert!(file.contains('\n'), "Codex writes it pretty-printed");
        let (line, s) = check_session(&file).expect("a session");
        assert!(!line.contains('\n') && serde_json::from_str::<Value>(&line).expect("json") == serde_json::from_str::<Value>(&file).expect("json"), "one line, the same JSON");
        assert_eq!((s.account_id.as_str(), s.user_id.as_str(), s.plan.as_deref()), ("acct-made-up-1", "user-made-up-1", Some("Plus")));
        assert_eq!(s.last_refresh, xenonet_text::time::parse_iso("2026-11-30T09:15:00.123Z").map(|ms| ms as u64));
        assert!(!format!("{s:?}").contains("made-up-refresh") && !format!("{s:?}").contains("made-up-access"));
        assert_eq!(tokens_of(&file).len(), 3);
        assert!(tokens_of(&file).iter().any(|t| t == "made-up-refresh-token-0123"));
    }

    #[test]
    fn what_is_not_a_chatgpt_session_is_refused_in_words() {
        let good = session_file("a", "u", "made-up-refresh-token-0123", "2026-11-30T09:15:00Z");
        let with = |f: &dyn Fn(&mut Value)| {
            let mut v: Value = serde_json::from_str(&good).expect("json");
            f(&mut v);
            v.to_string()
        };
        let cases: Vec<(String, &str)> = vec![
            ("not json".into(), "not JSON"),
            (with(&|v| v["auth_mode"] = json!("apikey")), "auth_mode"),
            (with(&|v| v["auth_mode"] = Value::Null), "auth_mode"),
            (with(&|v| v["tokens"]["refresh_token"] = json!("")), "refresh token"),
            (with(&|v| v["tokens"]["access_token"] = json!("  ")), "access token"),
            (with(&|v| v["tokens"] = Value::Null), "access token"),
            (with(&|v| v["tokens"]["id_token"] = json!("not.a-jwt")), "id token"),
            (with(&|v| v["tokens"]["id_token"] = json!("a.b.c.d")), "id token"),
            (with(&|v| v["tokens"].as_object_mut().expect("o").remove("id_token").map_or((), drop)), "id token"),
            (with(&|v| v["OPENAI_API_KEY"] = json!("sk-made-up-key-0123456789")), "beside"),
            (with(&|v| v["personal_access_token"] = json!("at-made-up")), "beside"),
            // What the cell wrote about itself must agree with itself: field and claims, and the access token's.
            (with(&|v| v["tokens"]["account_id"] = json!("acct-someone-else")), "account field"),
            (with(&|v| v["tokens"].as_object_mut().expect("o").remove("account_id").map_or((), drop)), "account field"),
            (with(&|v| v["tokens"]["id_token"] = json!(jwt(&json!({ "https://api.openai.com/auth": { "chatgpt_account_id": "a" } })))), "names no user"),
            (with(&|v| v["tokens"]["id_token"] = json!(jwt(&json!({ "https://api.openai.com/auth": { "chatgpt_user_id": "u" } })))), "names no ChatGPT account"),
            (with(&|v| v["tokens"]["access_token"] = json!("made-up-access-token-0123")), "access token is not one"),
            (
                with(&|v| {
                    v["tokens"]["access_token"] = json!(jwt(&json!({ "https://api.openai.com/auth": { "chatgpt_account_id": "acct-someone-else", "chatgpt_user_id": "u" } })));
                }),
                "access token does not name the account",
            ),
            (with(&|v| v["tokens"]["access_token"] = json!(jwt(&json!({ "https://api.openai.com/auth": { "chatgpt_user_id": "u" } })))), "access token does not name the account"),
            (
                with(&|v| v["tokens"]["access_token"] = json!(jwt(&json!({ "https://api.openai.com/auth": { "chatgpt_account_id": "a", "chatgpt_user_id": "someone-else" } })))),
                "another user",
            ),
            (with(&|v| v["tokens"]["oauth_provenance"]["issuer"] = json!("https://auth.openai.com ")), "issued by"),
            (with(&|v| v["tokens"]["oauth_provenance"]["client_id"] = json!(" app_EMoamEEZ73f0CkXaXp7hrann")), "issued by"),
            (with(&|v| v["tokens"]["oauth_provenance"]["issuer"] = json!("https://auth.evil.example")), "issued by"),
            (with(&|v| v["tokens"]["oauth_provenance"]["client_id"] = json!("app_other")), "issued by"),
            (with(&|v| v["tokens"].as_object_mut().expect("o").remove("oauth_provenance").map_or((), drop)), "issued by"),
            (with(&|v| v["bedrock_api_key"] = json!({ "api_key": "made-up", "region": "us-east-1" })), "another kind"),
            (with(&|v| v["bedrock_access_keys"] = json!({ "access_key_id": "made-up" })), "another kind"),
            (with(&|v| v["other_sessions"] = json!([{ "tokens": { "refresh_token": "made-up-other" } }])), "another account's"),
            ("x".repeat(70_000), "too large"),
        ];
        for (bad, why) in cases {
            let said = check_session(&bad).expect_err(why);
            assert!(said.contains(why), "{why}: {said}");
            assert!(!said.contains("made-up"), "no token in what is said: {said}");
        }
    }

    #[test]
    fn two_sessions_are_one_login_only_for_the_same_account_and_user() {
        let of = |acct: &str, user: &str| check_session(&session_file(acct, user, "made-up-refresh-token-0123", "2026-11-30T09:15:00Z")).expect("session").1;
        assert!(of("a", "u").same_login(&of("a", "u")));
        assert!(!of("a", "u").same_login(&of("b", "u")) && !of("a", "u").same_login(&of("a", "v")));
        // Sessions that name no one are not one login, whatever else they share.
        let nobody = Session { account_id: String::new(), user_id: String::new(), login: None, plan: None, last_refresh: None };
        assert!(!nobody.same_login(&nobody.clone()));
        let no_user = Session { user_id: String::new(), ..of("a", "u") };
        assert!(!no_user.same_login(&no_user.clone()));
        // Codex's own id of the login, where both have one: a second sign-in
        // of the same person is another login, and a refresh of one is not.
        let login = |id: &str| Session { login: Some(id.into()), ..of("a", "u") };
        assert!(login("one").same_login(&login("one")) && !login("one").same_login(&login("two")));
        assert!(login("one").same_login(&of("a", "u")), "a file from before Codex wrote it");
    }

    #[test]
    fn a_refresh_can_be_forced_by_ageing_the_copy_and_only_its_last_refresh_changes() {
        let file = check_session(&session_file("a", "u", "made-up-refresh-token-0123", "2026-11-30T09:15:00Z")).expect("session").0;
        let now = xenonet_text::time::parse_iso("2026-11-30T12:00:00Z").expect("now");
        let old = aged(&file, 9, now).expect("aged");
        let (a, b): (Value, Value) = (serde_json::from_str(&file).expect("json"), serde_json::from_str(&old).expect("json"));
        assert_eq!(b["last_refresh"], "2026-11-21T12:00:00.000Z");
        assert_eq!((&a["tokens"], &a["auth_mode"]), (&b["tokens"], &b["auth_mode"]));
        assert!(aged("{}", 9, now).is_none());
    }

    #[test]
    fn codexs_refresh_failures_are_read_and_a_models_talk_of_signing_in_is_not_checked_here() {
        for m in [
            "Your access token could not be refreshed because your refresh token has expired. Please log out and sign in again.",
            "Your access token could not be refreshed because your refresh token was already used. Please log out and sign in again.",
            "Your access token could not be refreshed because your refresh token was revoked. Please log out and sign in again.",
            "Your access token could not be refreshed. Please log out and sign in again.",
            "Your access token could not be refreshed because you have since logged out or signed in to another account. Please sign in again.",
        ] {
            assert!(refresh_failed(m), "{m}");
        }
        assert!(!refresh_failed("rate limit reached") && !refresh_failed(""));
    }

    #[test]
    fn a_second_accounts_tokens_are_taken_out_of_text_too() {
        let mut v: Value = serde_json::from_str(&session_file("a", "u", "made-up-refresh-token-0123", "2026-12-23T09:15:00Z")).expect("json");
        // As Codex writes a file with room for a second account and none in it.
        v["session"] = json!({ "last_used_at": "2026-12-23T09:15:00Z" });
        v["other_sessions"] = json!([]);
        assert!(check_session(&v.to_string()).is_ok());
        v["other_sessions"] = json!([{ "tokens": { "id_token": "short", "access_token": "made-up-other-access", "refresh_token": "made-up-other-refresh" } }]);
        let tokens = tokens_of(&v.to_string());
        assert_eq!(tokens.len(), 5);
        assert!(tokens.contains(&"made-up-other-refresh".into()) && tokens.contains(&"made-up-refresh-token-0123".into()));
    }

    /// What a real Codex did (`node scripts/integrations.mjs probe openai`).
    fn contract() -> Value {
        serde_json::from_str(include_str!("../../../integrations/openai/contract/sign-in.json")).expect("the contract")
    }

    #[test]
    fn the_prompt_of_the_codex_last_checked_is_read() {
        let c = contract();
        let prompt = device_prompt(c["signIn"]["prompt"].as_str().expect("a prompt"));
        assert_eq!(prompt, Ok(Some(DevicePrompt { link: DEVICE_LINK.into(), code: "ABCD-12345".into() })));
        assert!(device_not_enabled(c["deviceOff"]["said"].as_str().expect("words")));
        assert_eq!(c["signIn"]["login"][0]["fields"]["client_id"], CLIENT_ID);
        for path in ["token", "revoke"] {
            assert!(c["addresses"].as_array().expect("addresses").contains(&json!(format!("{ISSUER}/oauth/{path}"))), "{path}");
        }
    }

    #[test]
    fn the_sign_in_codex_leaves_is_read_whole() {
        // Every field Codex writes, and no other: one that goes, or that
        // arrives, is looked at before it is relied on.
        let mut v: Value = serde_json::from_str(&session_file("a", "u", "made-up-refresh-token-0123", "2026-12-23T17:13:17.551060672Z")).expect("json");
        v["tokens"]["login_owner_id"] = json!("made-up-login");
        fn fields(v: &Value, at: &str) -> Vec<String> {
            match v {
                Value::Object(o) => o.iter().flat_map(|(k, x)| fields(x, &if at.is_empty() { k.clone() } else { format!("{at}.{k}") })).collect(),
                v => vec![format!("{at}: {}", if v.is_null() { "null" } else { "string" })],
            }
        }
        let (mut ours, mut theirs) =
            (fields(&v, ""), contract()["signIn"]["session"].as_array().expect("fields").iter().map(|f| f.as_str().expect("text").to_owned()).collect::<Vec<_>>());
        ours.sort();
        theirs.sort();
        assert_eq!(ours, theirs);
        let (line, s) = check_session(&v.to_string()).expect("a session");
        assert_eq!((s.login.as_deref(), s.last_refresh.is_some()), (Some("made-up-login"), true));
        assert!(line.contains("made-up-login"), "what is kept has it, so Codex finds its login the same");
        assert_eq!(contract()["signIn"]["refreshKeepsLogin"], true);
    }

    #[test]
    fn each_way_a_refresh_is_refused_is_told_from_codexs_words() {
        let c = contract();
        let refused = c["refreshRefused"].as_object().expect("ways");
        assert_eq!(refused.len(), 4);
        for (code, lines) in refused {
            let last = lines.as_array().and_then(|l| l.last()).and_then(Value::as_str).expect("a last line");
            assert!(last.starts_with("turn.failed: ") && refresh_failed(last), "{code}: {last}");
        }
    }

    #[test]
    fn a_plan_is_named_as_codex_names_it() {
        let plans: std::collections::BTreeMap<String, String> = serde_json::from_str(include_str!("../../../integrations/openai/contract/plans.json")).expect("the plans");
        assert!(plans.len() > 20);
        for (id, name) in &plans {
            assert_eq!(&plan_name(id), name, "{id}");
        }
        assert_eq!((plan_name("PLUS"), plan_name("hc"), plan_name("a-new-one")), ("Plus".into(), "Enterprise".into(), "a-new-one".into()));
    }
}
