//! The proxy itself: hyper in front, reqwest behind.

use crate::provider::{Credential, Provider};
use crate::refusal::Refusal;
use bytes::Bytes;
use futures::stream;
use http_body_util::{combinators::UnsyncBoxBody, BodyExt as _, Full, LengthLimitError, Limited, StreamBody};
use hyper::body::{Frame, Incoming};
use hyper::header::{HeaderMap, HeaderName, HeaderValue};
use hyper::{Request, Response, StatusCode};
use hyper_util::rt::{TokioIo, TokioTimer};
use std::convert::Infallible;
use std::fmt;
use std::net::{Ipv4Addr, SocketAddr};
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::net::TcpListener;
use tokio::task::JoinSet;

/// The most a body may be. Anthropic takes 32 MB, OpenAI no more than 50.
const MAX_BODY: usize = 32 * 1024 * 1024;
/// How many connections are served at once; the next waits its turn.
const MAX_CONNECTIONS: usize = 16;
/// How long a run may take over a request's headers, and over its body.
const REQUEST_TIME: Duration = Duration::from_secs(60);
/// How long the provider may stay silent. A model can think for minutes.
const SILENCE: Duration = Duration::from_secs(600);

type Body = UnsyncBoxBody<Bytes, reqwest::Error>;

/// What one request left in the log: never a header, a body or a word of
/// the run's own but the path, cut and with anything odd in it replaced.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Line {
    pub method: String,
    pub path: String,
    /// What the run was answered.
    pub status: u16,
    pub bytes_in: u64,
    pub bytes_out: u64,
    pub refused: Option<Refusal>,
}

impl fmt::Display for Line {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} {} {} in={} out={}", self.method, self.path, self.status, self.bytes_in, self.bytes_out)?;
        match &self.refused {
            Some(r) => write!(f, " refused={} ({r})", r.code()),
            None => Ok(()),
        }
    }
}

/// Where the lines go: somewhere the run can't write.
pub type Log = Arc<dyn Fn(Line) + Send + Sync>;

/// A proxy for one run and one provider.
pub struct Proxy {
    provider: Provider,
    origin: String,
    signed: (HeaderName, HeaderValue),
    placeholder: String,
    client: reqwest::Client,
    log: Log,
}

impl fmt::Debug for Proxy {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Proxy({:?})", self.provider)
    }
}

impl Proxy {
    /// A proxy that passes calls on to the provider, with a placeholder of its own.
    pub fn new(provider: Provider, credential: &Credential, log: Log) -> Result<Proxy, String> {
        Proxy::make(provider, provider.origin().to_owned(), credential, log, false)
    }

    /// The same in front of a stand-in for the provider on this machine's
    /// loopback, for tests.
    pub fn before_a_stand_in(provider: Provider, at: SocketAddr, credential: &Credential, log: Log) -> Result<Proxy, String> {
        if !at.ip().is_loopback() {
            return Err("a stand-in for the provider must be on this machine".to_owned());
        }
        Proxy::make(provider, format!("http://{at}"), credential, log, true)
    }

    fn make(provider: Provider, origin: String, credential: &Credential, log: Log, stand_in: bool) -> Result<Proxy, String> {
        let signed = provider.sign(credential).ok_or("the sign-in isn't one that can be sent")?;
        // Another part of the process may have put the same provider in place.
        #[expect(deprecated, reason = "ring, as xenonet_os::net::tls_provider says")]
        let _ = rustls::crypto::ring::default_provider().install_default();
        // No redirect: the credential goes to the one host.
        let mut client = reqwest::Client::builder().redirect(reqwest::redirect::Policy::none()).connect_timeout(Duration::from_secs(30)).read_timeout(SILENCE);
        client = if stand_in { client.no_proxy() } else { client.https_only(true) };
        let mut random = [0u8; 24];
        getrandom::fill(&mut random).map_err(|e| format!("no random bytes for the placeholder: {e}"))?;
        let placeholder = random.iter().fold("xn-placeholder-".to_owned(), |s, b| format!("{s}{b:02x}"));
        Ok(Proxy { provider, origin, signed, placeholder, client: client.build().map_err(|e| e.to_string())?, log })
    }

    /// What the run is given in place of the sign-in. It is good at this
    /// proxy alone.
    pub fn placeholder(&self) -> &str {
        &self.placeholder
    }

    /// Listens on a loopback port the system picks, until the answer is dropped.
    pub async fn listen(self) -> std::io::Result<Running> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await?;
        let address = listener.local_addr()?;
        let proxy = Arc::new(self);
        let mut tasks = JoinSet::new();
        tasks.spawn(async move {
            // Dropped with this task, so every connection ends with the proxy.
            let mut open = JoinSet::new();
            loop {
                while open.len() >= MAX_CONNECTIONS {
                    open.join_next().await;
                }
                match listener.accept().await {
                    Ok((stream, _)) => {
                        while open.try_join_next().is_some() {}
                        open.spawn(proxy.clone().serve(stream));
                    }
                    // Out of descriptors, most likely: not a loop that spins.
                    Err(_) => tokio::time::sleep(Duration::from_millis(100)).await,
                }
            }
        });
        Ok(Running { address, _tasks: tasks })
    }

    /// Serves one connection on whatever carries it: a socket, or the pipe
    /// into a cell that reaches no address of this machine.
    pub async fn serve<S: AsyncRead + AsyncWrite + Unpin + Send + 'static>(self: Arc<Self>, stream: S) {
        let service = hyper::service::service_fn(move |req| {
            let proxy = self.clone();
            async move { Ok::<_, Infallible>(proxy.answer(req).await) }
        });
        let _ = hyper::server::conn::http1::Builder::new().timer(TokioTimer::new()).header_read_timeout(REQUEST_TIME).serve_connection(TokioIo::new(stream), service).await;
    }

    async fn answer(&self, req: Request<Incoming>) -> Response<Body> {
        let mut entry = Entry {
            log: self.log.clone(),
            line: Line { method: plain(req.method().as_str()), path: plain(req.uri().path()), status: 0, bytes_in: 0, bytes_out: 0, refused: None },
        };
        let (target, headers, body) = match self.read(req, &mut entry.line).await {
            Ok(asked) => asked,
            Err(refusal) => return refuse(entry, refusal),
        };
        let sent = self.client.post(format!("{}{target}", self.origin)).headers(headers).header(self.signed.0.clone(), self.signed.1.clone()).body(body).send().await;
        match sent {
            Ok(from) => pass_back(entry, from),
            Err(e) => {
                entry.line.status = 502;
                said(entry, StatusCode::BAD_GATEWAY, "api_error", if e.is_timeout() { "The provider didn't answer in time." } else { "The provider couldn't be reached." })
            }
        }
    }

    /// The whole request, once every check has passed. The body is read only
    /// from a run that showed its placeholder.
    async fn read(&self, req: Request<Incoming>, line: &mut Line) -> Result<(&'static str, HeaderMap, Bytes), Refusal> {
        let target = self.provider.target(req.method(), req.uri().path_and_query().map_or("", |p| p.as_str()))?;
        // An absolute address asks for a proxy of another kind.
        if req.uri().authority().is_some() || req.headers().contains_key(hyper::header::UPGRADE) {
            return Err(Refusal::NotAModelCall);
        }
        self.holds_the_placeholder(req.headers())?;
        plain_json(req.headers())?;
        let headers = self.provider.headers(req.headers());
        let body = tokio::time::timeout(REQUEST_TIME, Limited::new(req.into_body(), MAX_BODY).collect())
            .await
            .map_err(|_| Refusal::NotJson)?
            .map_err(|e| if e.is::<LengthLimitError>() { Refusal::TooLarge } else { Refusal::NotJson })?
            .to_bytes();
        line.bytes_in = body.len() as u64;
        self.provider.check(&body)?;
        Ok((target, headers, body))
    }

    /// The run signs in with its placeholder and nothing else: a key of its
    /// own would be another account's, to send things out with.
    fn holds_the_placeholder(&self, headers: &HeaderMap) -> Result<(), Refusal> {
        let mut shown = 0;
        for name in ["authorization", "x-api-key"] {
            for value in headers.get_all(name) {
                let value = value.as_bytes();
                let value = if name == "authorization" { value.strip_prefix(b"Bearer ").ok_or(Refusal::Credential)? } else { value };
                // Not `==`, whose time says how much of it was right.
                let digest = |v: &[u8]| ring::digest::digest(&ring::digest::SHA256, v);
                if digest(value).as_ref() != digest(self.placeholder.as_bytes()).as_ref() {
                    return Err(Refusal::Credential);
                }
                shown += 1;
            }
        }
        (shown == 1).then_some(()).ok_or(Refusal::Credential)
    }
}

/// A body that says it is JSON, once, and isn't compressed.
fn plain_json(headers: &HeaderMap) -> Result<(), Refusal> {
    if headers.contains_key(hyper::header::CONTENT_ENCODING) {
        return Err(Refusal::Encoding);
    }
    let mut types = headers.get_all(hyper::header::CONTENT_TYPE).iter();
    let (one, more) = (types.next(), types.next());
    let is_json = one.and_then(|v| v.to_str().ok()).is_some_and(|v| {
        let v = v.to_ascii_lowercase();
        matches!(v.as_str(), "application/json" | "application/json; charset=utf-8" | "application/json;charset=utf-8")
    });
    (is_json && more.is_none()).then_some(()).ok_or(Refusal::Encoding)
}

/// A line that is written when the answer has gone out or been cut off.
struct Entry {
    log: Log,
    line: Line,
}

impl Drop for Entry {
    fn drop(&mut self) {
        (self.log)(self.line.clone());
    }
}

/// The provider's answer as it comes. Of its headers only the ones a client
/// reads: no cookie, and nothing that names the account.
fn pass_back(mut entry: Entry, from: reqwest::Response) -> Response<Body> {
    let status = from.status();
    entry.line.status = status.as_u16();
    let mut out = Response::builder().status(status);
    for (k, v) in from.headers() {
        let name = k.as_str();
        if matches!(name, "content-type" | "content-encoding" | "request-id" | "x-request-id" | "retry-after" | "retry-after-ms" | "x-should-retry") || name.contains("ratelimit") {
            out = out.header(k, v);
        }
    }
    let body = stream::unfold(Some((from, entry)), |open| async move {
        let (mut from, mut entry) = open?;
        match from.chunk().await {
            Ok(Some(chunk)) => {
                entry.line.bytes_out += chunk.len() as u64;
                Some((Ok(Frame::data(chunk)), Some((from, entry))))
            }
            Ok(None) => None,
            // The run sees the answer cut off, as it would have from the provider.
            Err(e) => Some((Err(e), None)),
        }
    });
    out.body(StreamBody::new(body).boxed_unsync()).unwrap_or_else(|_| Response::new(empty()))
}

fn empty() -> Body {
    Full::new(Bytes::new()).map_err(|e| match e {}).boxed_unsync()
}

/// An answer of the proxy's own, in the shape both providers' errors have.
fn said(mut entry: Entry, status: StatusCode, kind: &str, message: &str) -> Response<Body> {
    let text = serde_json::json!({ "type": "error", "error": { "type": kind, "message": message } }).to_string();
    entry.line.status = status.as_u16();
    entry.line.bytes_out = text.len() as u64;
    let mut out = Response::new(Full::new(Bytes::from(text)).map_err(|e| match e {}).boxed_unsync());
    *out.status_mut() = status;
    out.headers_mut().insert(hyper::header::CONTENT_TYPE, HeaderValue::from_static("application/json"));
    // What is left of a refused body isn't read as a next request.
    out.headers_mut().insert(hyper::header::CONNECTION, HeaderValue::from_static("close"));
    out
}

fn refuse(mut entry: Entry, refusal: Refusal) -> Response<Body> {
    let message = format!("XenoNet's model proxy refused this request: {refusal}.");
    entry.line.refused = Some(refusal);
    said(entry, StatusCode::FORBIDDEN, "permission_error", &message)
}

/// A method or path as it may be in a log: short, and plain characters alone.
fn plain(s: &str) -> String {
    s.chars().take(120).map(|c| if c.is_ascii_alphanumeric() || "/_-.%".contains(c) { c } else { '?' }).collect()
}

/// A proxy that is listening. Dropping it closes the port and every call
/// under way, and with it the placeholder is good for nothing.
#[derive(Debug)]
pub struct Running {
    address: SocketAddr,
    _tasks: JoinSet<()>,
}

impl Running {
    pub fn address(&self) -> SocketAddr {
        self.address
    }
}
