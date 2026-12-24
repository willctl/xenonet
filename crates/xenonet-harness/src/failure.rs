//! Why a call gave no answer: the kind, for the code that decides what to do next, and the
//! program's own words, for the person.

use chrono::{DateTime, Local, NaiveDate, NaiveDateTime, TimeZone};
use regex::Regex;
use std::sync::LazyLock;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    SignedOut,
    /// A usage limit, a rate limit or an empty balance. `Failure::retry_at` says until when, if the
    /// program did.
    RateLimited,
    ModelNotFound,
    /// The program isn't where it was found, or never was.
    NotInstalled,
    TimedOut,
    /// It answered, and not with what the schema asked for.
    BadOutput,
    /// The caller stopped it.
    Aborted,
    /// It could not be started, or ended with no word of why.
    Crashed,
    /// It refused how it was called.
    Config,
    Other,
}

impl Kind {
    pub fn as_str(self) -> &'static str {
        match self {
            Kind::SignedOut => "signed_out",
            Kind::RateLimited => "rate_limited",
            Kind::ModelNotFound => "model_not_found",
            Kind::NotInstalled => "not_installed",
            Kind::TimedOut => "timed_out",
            Kind::BadOutput => "bad_output",
            Kind::Aborted => "aborted",
            Kind::Crashed => "crashed",
            Kind::Config => "config",
            Kind::Other => "other",
        }
    }
}

#[derive(Clone, Debug)]
pub struct Failure {
    pub kind: Kind,
    /// Mostly the program's own words, neither cut nor redacted.
    pub message: String,
    /// When it may work again, in epoch milliseconds.
    pub retry_at: Option<i64>,
    pub ms: i64,
}

impl Failure {
    pub fn new(kind: Kind, message: impl Into<String>, ms: i64) -> Self {
        Failure { kind, message: message.into(), retry_at: None, ms }
    }
}

impl std::fmt::Display for Failure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for Failure {}

fn regex(pattern: &str) -> Regex {
    Regex::new(pattern).expect("a pattern written here, which the tests run")
}

/// The kind of failure a program's own words describe.
pub fn classify(text: &str) -> Kind {
    static KINDS: LazyLock<[(Regex, Kind); 4]> = LazyLock::new(|| {
        [
            (
                regex(
                    r"(?i)not logged in|log ?in again|sign in again|could not be refreshed|unauthori[sz]ed|\b401\b|login required|no auth|run /login|invalid api key|failed to authenticate|oauth token|authentication_error",
                ),
                Kind::SignedOut,
            ),
            (regex(r"(?i)usage limit|rate.?limit|\b429\b|quota exceeded|too many requests|hit your [a-z0-9 -]{0,30}limit|limit reached|credit balance"), Kind::RateLimited),
            (
                regex(
                    r"(?i)model[^\n]{0,80}(is not supported|not supported when|does not exist|not found|not available|is unavailable|unsupported|may not exist)|(unknown|invalid|unsupported) model|unsupported value[^\n]{0,80}(reasoning|effort)|is not supported with the [^\n]{0,60}model",
                ),
                Kind::ModelNotFound,
            ),
            (
                regex(
                    r"(?i)unknown configuration field|unknown feature|unexpected argument|error parsing -c|invalid value for|unknown option|argument missing|is invalid\. (allowed|must)",
                ),
                Kind::Config,
            ),
        ]
    });
    KINDS.iter().find(|(r, _)| r.is_match(text)).map_or(Kind::Other, |(_, k)| *k)
}

/// "try again at 3:45 PM", "resets 3:45pm", "resets 3pm" -> epoch ms, if the message says when.
pub fn retry_at(text: &str) -> Option<i64> {
    static AT: LazyLock<Regex> = LazyLock::new(|| regex(r"(?i)(?:try again (?:at|after)|resets(?: at)?) ([^.\n]+)"));
    static HM: LazyLock<Regex> = LazyLock::new(|| regex(r"(?i)([0-9]{1,2}):([0-9]{2})\s*(am|pm)?|([0-9]{1,2})\s*(am|pm)"));
    let when = AT.captures(text)?.get(1)?.as_str().trim();
    if let Some(t) = full_time(when) {
        return Some(t);
    }
    let c = HM.captures(when)?;
    let mut h: u32 = c.get(1).or(c.get(4))?.as_str().parse().ok()?;
    let m: u32 = c.get(2).map_or(Ok(0), |m| m.as_str().parse()).ok()?;
    match c.get(3).or(c.get(5)).map(|a| a.as_str().to_lowercase()).as_deref() {
        Some("pm") if h < 12 => h += 12,
        Some("am") if h == 12 => h = 0,
        _ => {}
    }
    let mut t = Local.from_local_datetime(&Local::now().date_naive().and_hms_opt(h, m, 0)?).earliest()?;
    if t < Local::now() {
        t += chrono::Duration::days(1);
    }
    Some(t.timestamp_millis())
}

/// A date with its time, in the forms JavaScript's `Date.parse` takes: a bare date is UTC, a date and time
/// with no zone is local.
fn full_time(s: &str) -> Option<i64> {
    if let Ok(t) = DateTime::parse_from_rfc3339(s).or_else(|_| DateTime::parse_from_rfc2822(s)) {
        return Some(t.timestamp_millis());
    }
    if let Ok(d) = NaiveDate::parse_from_str(s, "%Y-%m-%d") {
        return Some(d.and_hms_opt(0, 0, 0)?.and_utc().timestamp_millis());
    }
    let formats = ["%Y-%m-%dT%H:%M:%S%.f", "%Y-%m-%dT%H:%M", "%Y-%m-%d %H:%M:%S", "%Y-%m-%d %H:%M"];
    let t = formats.iter().find_map(|f| NaiveDateTime::parse_from_str(s, f).ok())?;
    t.and_local_timezone(Local).single().map(|t| t.timestamp_millis())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_failures() {
        for (text, kind) in [
            ("{\"detail\":\"The 'gpt-x' model is not supported when using Codex with a ChatGPT account.\"}", Kind::ModelNotFound),
            ("Unsupported value: 'ultra' is not supported with the 'gpt-5.5' model. Supported values are: 'low', 'medium'.", Kind::ModelNotFound),
            ("The model `nope` does not exist or you do not have access to it.", Kind::ModelNotFound),
            ("There's an issue with the selected model (claude-nope-9). It may not exist or you may not have access to it.", Kind::ModelNotFound),
            ("Error: 401 Unauthorized", Kind::SignedOut),
            ("Invalid API key · Please run /login", Kind::SignedOut),
            ("You've hit your usage limit.", Kind::RateLimited),
            ("You've hit your weekly limit · resets 3pm", Kind::RateLimited),
            ("error: unexpected argument '--foo'", Kind::Config),
            ("error: unknown option '--foo'", Kind::Config),
            ("something else", Kind::Other),
        ] {
            assert_eq!(classify(text), kind, "{text}");
        }
    }

    #[test]
    fn retry_time() {
        let now = Local::now().timestamp_millis();
        for text in ["Usage limit reached. Try again at 3:45 PM.", "You've hit your limit · resets 3pm", "resets at 15:45"] {
            let t = retry_at(text).unwrap_or_else(|| panic!("{text}"));
            assert!(t >= now && t - now <= 86_400_000 + 3_600_000, "{text}");
        }
        assert_eq!(retry_at("resets at 2030-01-02T03:04:05Z"), Some(1_893_553_445_000));
        assert_eq!(retry_at("resets 2030-01-02"), Some(1_893_542_400_000));
        assert!(retry_at("no time here").is_none());
    }
}
