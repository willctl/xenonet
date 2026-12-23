//! Why a request was refused: a fixed code and fixed words. Nothing of a
//! body or a header is in either but the name of a field or a type, and
//! that only when it is a plain short word.

use std::fmt;

/// A plain short word out of a request, or nothing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Name(Option<String>);

impl Name {
    pub(crate) fn new(s: &str) -> Name {
        let plain = !s.is_empty() && s.len() <= 48 && s.bytes().all(|b| b.is_ascii_alphanumeric() || b"_-.".contains(&b));
        // A word shaped like a key is never repeated.
        Name((plain && !s.starts_with("sk-")).then(|| s.to_owned()))
    }
}

impl fmt::Display for Name {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.0.as_deref().unwrap_or("(a name not shown)"))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refusal {
    /// A path or method that isn't a model call of the provider.
    NotAModelCall,
    /// No placeholder, a wrong one, or a credential of the run's own.
    Credential,
    /// A body that isn't plain, uncompressed JSON by its headers.
    Encoding,
    /// Too many bytes, or too many values in them.
    TooLarge,
    NotJson,
    RepeatedKey,
    /// Servers for the provider to connect to.
    McpServers,
    /// A tool the provider runs itself.
    ServerTool(Name),
    /// Content the provider would fetch from an address.
    ByUrl,
    /// Content or a context kept at the provider, which this can't look at.
    Stored(Name),
    /// A field this doesn't know.
    Field(Name),
    /// A kind of content this doesn't know.
    Content(Name),
    /// The shape isn't the one the provider documents.
    Shape(&'static str),
}

impl Refusal {
    /// A stable code, for the log and the tests.
    pub fn code(&self) -> &'static str {
        match self {
            Refusal::NotAModelCall => "not-a-model-call",
            Refusal::Credential => "credential",
            Refusal::Encoding => "encoding",
            Refusal::TooLarge => "too-large",
            Refusal::NotJson => "not-json",
            Refusal::RepeatedKey => "repeated-key",
            Refusal::McpServers => "mcp-servers",
            Refusal::ServerTool(_) => "server-tool",
            Refusal::ByUrl => "by-url",
            Refusal::Stored(_) => "stored",
            Refusal::Field(_) => "field",
            Refusal::Content(_) => "content",
            Refusal::Shape(_) => "shape",
        }
    }
}

impl fmt::Display for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Refusal::NotAModelCall => f.write_str("only model calls are passed on"),
            Refusal::Credential => f.write_str("the request doesn't carry this run's placeholder alone"),
            Refusal::Encoding => f.write_str("the body must be plain JSON, not compressed or of another type"),
            Refusal::TooLarge => f.write_str("the body is too large"),
            Refusal::NotJson => f.write_str("the body isn't one JSON document"),
            Refusal::RepeatedKey => f.write_str("the body gives a key twice in one object"),
            Refusal::McpServers => f.write_str("the request names servers for the provider to connect to"),
            Refusal::ServerTool(n) => write!(f, "the provider would run this tool itself: {n}"),
            Refusal::ByUrl => f.write_str("the provider would fetch content from an address"),
            Refusal::Stored(n) => write!(f, "the request refers to something kept at the provider: {n}"),
            Refusal::Field(n) => write!(f, "a field this proxy doesn't know: {n}"),
            Refusal::Content(n) => write!(f, "a kind of content this proxy doesn't know: {n}"),
            Refusal::Shape(what) => write!(f, "{what} isn't in the shape the provider documents"),
        }
    }
}
