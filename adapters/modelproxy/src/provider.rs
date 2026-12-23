//! The providers a proxy can stand in front of, one at a time: where the
//! model calls go, which requests are model calls, and which headers are
//! passed on. An address comes from here alone, never from the environment
//! or the run.

use crate::refusal::Refusal;
use crate::{anthropic, json, openai};
use hyper::header::{HeaderMap, HeaderName, HeaderValue};

/// The API a proxy passes calls on to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Provider {
    /// Anthropic's Messages API.
    Anthropic,
    /// OpenAI's Responses API, with an API key. A ChatGPT session goes to
    /// another host and is refreshed by Codex itself, so it isn't one of these.
    OpenAi,
}

/// The real sign-in, held here and sent to the provider alone.
pub enum Credential {
    /// An API key.
    Key(String),
    /// A token of a person's own sign-in.
    Token(String),
}

impl std::fmt::Debug for Credential {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Credential(kept out)")
    }
}

impl Provider {
    pub(crate) fn origin(self) -> &'static str {
        match self {
            Provider::Anthropic => "https://api.anthropic.com",
            Provider::OpenAi => "https://api.openai.com",
        }
    }

    /// The path and query to ask the provider for, when the request is a
    /// model call. Compared whole, so there is nothing to normalize: a path
    /// with an escape, a dot segment or another query isn't one.
    pub(crate) fn target(self, method: &hyper::Method, path_and_query: &str) -> Result<&'static str, Refusal> {
        let calls: &[&'static str] = match self {
            Provider::Anthropic => &["/v1/messages", "/v1/messages?beta=true", "/v1/messages/count_tokens", "/v1/messages/count_tokens?beta=true"],
            Provider::OpenAi => &["/v1/responses"],
        };
        calls.iter().copied().find(|c| method == hyper::Method::POST && *c == path_and_query).ok_or(Refusal::NotAModelCall)
    }

    /// Whether a body is a model call that has the provider reach nothing.
    pub fn check(self, body: &[u8]) -> Result<(), Refusal> {
        let v = json::read(body).map_err(|e| match e {
            json::Unreadable::NotJson => Refusal::NotJson,
            json::Unreadable::RepeatedKey => Refusal::RepeatedKey,
            json::Unreadable::TooMany => Refusal::TooLarge,
        })?;
        match self {
            Provider::Anthropic => anthropic::check(&v),
            Provider::OpenAi => openai::check(&v),
        }
    }

    /// The headers of the run's that go on. Any other is dropped: one that
    /// signs in, names an organization or asks for something is not the run's to send.
    fn passes(self, name: &str) -> bool {
        let shared = ["content-type", "accept", "accept-encoding", "user-agent", "x-client-request-id"];
        let (names, families): (&[&str], &[&str]) = match self {
            Provider::Anthropic => (&["anthropic-version", "anthropic-beta", "anthropic-dangerous-direct-browser-access", "x-app"], &["x-stainless-", "x-claude-code-"]),
            Provider::OpenAi => (&["openai-beta", "originator", "session-id", "thread-id", "version", "x-openai-internal-codex-responses-lite"], &["x-codex-"]),
        };
        shared.contains(&name) || names.contains(&name) || families.iter().any(|f| name.starts_with(f))
    }

    pub(crate) fn headers(self, from: &HeaderMap) -> HeaderMap {
        from.iter().filter(|(k, _)| self.passes(k.as_str())).fold(HeaderMap::new(), |mut out, (k, v)| {
            out.append(k.clone(), v.clone());
            out
        })
    }

    /// The header the real credential goes in, or nothing when it can't be one.
    pub(crate) fn sign(self, credential: &Credential) -> Option<(HeaderName, HeaderValue)> {
        let (name, text) = match (self, credential) {
            (Provider::Anthropic, Credential::Key(k)) => (HeaderName::from_static("x-api-key"), k.clone()),
            (_, Credential::Key(t) | Credential::Token(t)) => (hyper::header::AUTHORIZATION, format!("Bearer {t}")),
        };
        let secret = match credential {
            Credential::Key(s) | Credential::Token(s) => s,
        };
        if secret.is_empty() || !secret.bytes().all(|b| b.is_ascii_graphic()) {
            return None;
        }
        let mut value = HeaderValue::from_str(&text).ok()?;
        value.set_sensitive(true);
        Some((name, value))
    }
}
