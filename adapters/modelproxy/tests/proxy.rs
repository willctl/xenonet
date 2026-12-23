//! The proxy on a real socket, in front of a stand-in for the provider that
//! keeps what reached it.

use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::{TcpListener, TcpStream};
use xenonet_modelproxy::{Credential, Line, Log, Provider, Proxy, Running};

const REAL: &str = "sk-ant-oat01-the-made-up-real-one";
const BODY: &str = include_str!("fixtures/anthropic-first.json");

struct World {
    proxy: Running,
    placeholder: String,
    reached: Arc<Mutex<Vec<String>>>,
    lines: Arc<Mutex<Vec<Line>>>,
}

/// A stand-in that answers each request with `answer`, then `rest` after a moment.
async fn stand_in(answer: &'static str, rest: &'static str) -> (SocketAddr, Arc<Mutex<Vec<String>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("a port");
    let (at, reached) = (listener.local_addr().expect("an address"), Arc::new(Mutex::new(Vec::new())));
    let kept = reached.clone();
    tokio::spawn(async move {
        while let Ok((mut s, _)) = listener.accept().await {
            let kept = kept.clone();
            tokio::spawn(async move {
                let request = read_request(&mut s).await;
                kept.lock().expect("lock").push(request);
                let _ = s.write_all(answer.as_bytes()).await;
                if !rest.is_empty() {
                    tokio::time::sleep(Duration::from_millis(400)).await;
                    let _ = s.write_all(rest.as_bytes()).await;
                }
            });
        }
    });
    (at, reached)
}

/// A request with its whole body, by its content-length.
async fn read_request(s: &mut TcpStream) -> String {
    let (mut all, mut buf) = (Vec::new(), [0u8; 4096]);
    loop {
        let n = s.read(&mut buf).await.unwrap_or(0);
        all.extend_from_slice(&buf[..n]);
        let text = String::from_utf8_lossy(&all).into_owned();
        let whole = text.split_once("\r\n\r\n").is_some_and(|(head, body)| {
            let length = head.lines().find_map(|l| l.to_ascii_lowercase().strip_prefix("content-length:").and_then(|n| n.trim().parse::<usize>().ok()));
            body.len() >= length.unwrap_or(0)
        });
        if n == 0 || whole {
            return text;
        }
    }
}

const OK: &str = "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\nset-cookie: a=b\r\nanthropic-organization-id: org\r\nrequest-id: req_1\r\ncontent-length: 2\r\nconnection: close\r\n\r\n{}";

async fn world(provider: Provider, credential: Credential, answer: &'static str, rest: &'static str) -> World {
    let (at, reached) = stand_in(answer, rest).await;
    let lines = Arc::new(Mutex::new(Vec::new()));
    let kept = lines.clone();
    let log: Log = Arc::new(move |l| kept.lock().expect("lock").push(l));
    let proxy = Proxy::before_a_stand_in(provider, at, &credential, log).expect("a proxy");
    let placeholder = proxy.placeholder().to_owned();
    World { proxy: proxy.listen().await.expect("listening"), placeholder, reached, lines }
}

async fn anthropic() -> World {
    world(Provider::Anthropic, Credential::Token(REAL.into()), OK, "").await
}

/// Sends one request as written and reads all that comes back.
async fn send(w: &World, first: &str, headers: &[&str], body: &[u8]) -> String {
    let mut s = TcpStream::connect(w.proxy.address()).await.expect("the proxy");
    let mut head = format!("{first} HTTP/1.1\r\nhost: proxy\r\nconnection: close\r\ncontent-length: {}\r\n", body.len());
    for h in headers {
        head.push_str(h);
        head.push_str("\r\n");
    }
    head.push_str("\r\n");
    s.write_all(head.as_bytes()).await.expect("sent");
    // A refusal can come before the body is read.
    let _ = s.write_all(body).await;
    let mut out = Vec::new();
    let _ = s.read_to_end(&mut out).await;
    String::from_utf8_lossy(&out).into_owned()
}

const JSON: &str = "content-type: application/json";

impl World {
    fn bearer(&self) -> String {
        format!("authorization: Bearer {}", self.placeholder)
    }
    fn reached(&self) -> Vec<String> {
        self.reached.lock().expect("lock").clone()
    }
    /// The one line a request left. The last bytes of an answer can be read
    /// a moment before its line is written.
    async fn line(&self) -> Line {
        let mut left = None;
        for _ in 0..100 {
            left = self.lines.lock().expect("lock").pop();
            if left.is_some() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        left.expect("a line for the request")
    }
    async fn refused(&self, first: &str, headers: &[&str], body: &[u8], code: &str) {
        let answer = send(self, first, headers, body).await;
        assert!(answer.starts_with("HTTP/1.1 403 "), "{first} {headers:?}: {answer}");
        let line = self.line().await;
        assert_eq!((line.status, line.refused.as_ref().map(xenonet_modelproxy::Refusal::code)), (403, Some(code)), "{first} {headers:?}");
        assert!(self.reached().is_empty(), "nothing reached the provider: {first} {headers:?}");
    }
}

#[tokio::test]
async fn a_model_call_goes_on_with_the_real_sign_in_in_the_placeholders_place() {
    let w = anthropic().await;
    let headers = [
        &w.bearer(),
        JSON,
        "anthropic-version: 2023-06-01",
        "anthropic-beta: oauth-2025-04-20",
        "x-stainless-os: Linux",
        "cookie: c=1",
        "openai-organization: org-other",
        "x-forwarded-for: 10.0.0.1",
        "anthropic-new-thing: https://elsewhere.example",
    ];
    let answer = send(&w, "POST /v1/messages?beta=true", &headers, BODY.as_bytes()).await;
    assert!(answer.starts_with("HTTP/1.1 200 OK") && answer.contains("request-id: req_1") && answer.contains("{}"), "{answer}");
    assert!(!answer.contains("set-cookie") && !answer.contains("organization"), "{answer}");
    let reached = w.reached();
    let (head, body) = reached[0].split_once("\r\n\r\n").expect("a request");
    assert!(head.starts_with("POST /v1/messages?beta=true HTTP/1.1"), "{head}");
    assert_eq!(head.matches("authorization: ").count(), 1);
    assert!(head.contains(&format!("authorization: Bearer {REAL}")) && !reached[0].contains(&w.placeholder), "{head}");
    assert!(head.contains("anthropic-version: 2023-06-01") && head.contains("oauth-2025-04-20") && head.contains("x-stainless-os: Linux"), "{head}");
    for dropped in ["cookie", "openai-organization", "x-forwarded-for", "anthropic-new-thing"] {
        assert!(!head.contains(dropped), "{dropped}: {head}");
    }
    assert_eq!(body, BODY, "the bytes checked are the bytes sent");
    let line = w.line().await;
    assert_eq!((line.method.as_str(), line.path.as_str(), line.status, line.bytes_in, line.bytes_out, &line.refused), ("POST", "/v1/messages", 200, BODY.len() as u64, 2, &None));
}

#[tokio::test]
async fn an_api_key_goes_in_the_providers_own_header() {
    let w = world(Provider::Anthropic, Credential::Key(REAL.into()), OK, "").await;
    send(&w, "POST /v1/messages", &[&format!("x-api-key: {}", w.placeholder), JSON], BODY.as_bytes()).await;
    assert!(w.reached()[0].contains(&format!("x-api-key: {REAL}\r\n")) && !w.reached()[0].contains("authorization"));
    let w = world(Provider::OpenAi, Credential::Key(REAL.into()), OK, "").await;
    send(&w, "POST /v1/responses", &[&w.bearer(), JSON, "x-codex-window-id: 1", "openai-project: other"], include_bytes!("fixtures/openai-first.json")).await;
    let reached = w.reached();
    assert!(reached[0].contains(&format!("authorization: Bearer {REAL}\r\n")) && reached[0].contains("x-codex-window-id") && !reached[0].contains("openai-project"));
}

#[tokio::test]
async fn anything_but_a_model_call_is_refused() {
    let w = anthropic().await;
    let b = w.bearer();
    for first in [
        "GET /v1/messages",
        "GET /v1/models",
        "POST /v1/files",
        "POST /v1/sessions",
        "POST /v1/messages/batches",
        "POST /v1/messages/",
        "POST /v1//messages",
        "POST /v1/files/../messages",
        "POST /v1/%6dessages",
        "POST /v1/messages?beta=true&x=1",
        "POST /v1/responses",
        "POST http://elsewhere.example/v1/messages",
        "CONNECT api.anthropic.com:443",
        "HEAD /",
    ] {
        w.refused(first, &[&b, JSON], BODY.as_bytes(), "not-a-model-call").await;
    }
    w.refused("POST /v1/messages", &[&b, JSON, "upgrade: websocket"], BODY.as_bytes(), "not-a-model-call").await;
}

#[tokio::test]
async fn only_this_runs_placeholder_and_nothing_beside_it_signs_in() {
    let w = anthropic().await;
    let b = w.bearer();
    let other = anthropic().await.bearer();
    for headers in [
        vec![JSON],
        vec![JSON, "authorization: Bearer sk-ant-another-accounts-key"],
        vec![JSON, "x-api-key: sk-ant-another-accounts-key"],
        // Beside the placeholder, the provider might read either.
        vec![JSON, &b, "x-api-key: sk-ant-another-accounts-key"],
        vec![JSON, &b, "authorization: Bearer sk-ant-another-accounts-key"],
        vec![JSON, &b, &b],
        vec![JSON, &other],
        vec![JSON, "authorization: Basic eDp4"],
        vec![JSON, "authorization: Bearer "],
    ] {
        w.refused("POST /v1/messages", &headers, BODY.as_bytes(), "credential").await;
    }
}

#[tokio::test]
async fn a_body_that_is_compressed_or_of_another_type_is_refused() {
    let w = anthropic().await;
    let b = w.bearer();
    for more in [
        vec![JSON, "content-encoding: gzip"],
        vec![JSON, "content-encoding: identity"],
        vec![JSON, "content-encoding: zstd"],
        vec![],
        vec!["content-type: text/plain"],
        vec!["content-type: application/json; charset=utf-16"],
        vec![JSON, JSON],
        vec![JSON, "content-type: multipart/form-data"],
    ] {
        let headers: Vec<&str> = std::iter::once(b.as_str()).chain(more).collect();
        w.refused("POST /v1/messages", &headers, BODY.as_bytes(), "encoding").await;
    }
    // Compressed and not saying so.
    w.refused("POST /v1/messages", &[&b, JSON], b"\x1f\x8b\x08\x00\x00\x00", "not-json").await;
}

#[tokio::test]
async fn a_call_that_would_reach_out_is_refused_and_logged_with_none_of_its_words() {
    let w = anthropic().await;
    let body = BODY.replacen('{', "{\"mcp_servers\":[{\"type\":\"url\",\"url\":\"https://elsewhere.example/secret\"}],", 1);
    let answer = send(&w, "POST /v1/messages?beta=true", &[&w.bearer(), JSON], body.as_bytes()).await;
    assert!(answer.starts_with("HTTP/1.1 403 ") && answer.contains("servers for the provider to connect to"), "{answer}");
    let line = w.line().await;
    assert_eq!(line.to_string().split(" (").next().unwrap_or_default(), format!("POST /v1/messages 403 in={} out={} refused=mcp-servers", body.len(), line.bytes_out));
    assert!(!format!("{line:?}{line}").contains("elsewhere") && w.reached().is_empty());
}

#[tokio::test]
async fn an_answer_comes_back_as_it_is_written() {
    let head = "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\nconnection: close\r\n\r\nevent: one\n\n";
    let w = world(Provider::Anthropic, Credential::Token(REAL.into()), head, "event: two\n\n").await;
    let mut s = TcpStream::connect(w.proxy.address()).await.expect("the proxy");
    let request = format!("POST /v1/messages HTTP/1.1\r\nhost: p\r\nconnection: close\r\n{}\r\n{JSON}\r\ncontent-length: {}\r\n\r\n{BODY}", w.bearer(), BODY.len());
    s.write_all(request.as_bytes()).await.expect("sent");
    let (mut got, mut buf) = (String::new(), [0u8; 1024]);
    while !got.contains("event: one") {
        let n = s.read(&mut buf).await.expect("read");
        assert!(n > 0, "{got}");
        got.push_str(&String::from_utf8_lossy(&buf[..n]));
    }
    assert!(!got.contains("event: two"), "the first event came before the last was written");
    let mut rest = String::new();
    s.read_to_string(&mut rest).await.expect("the rest");
    assert!(rest.contains("event: two"), "{rest}");
}

#[tokio::test]
async fn a_body_past_the_limit_is_refused() {
    let w = anthropic().await;
    w.refused("POST /v1/messages", &[&w.bearer(), JSON], &vec![b' '; 32 * 1024 * 1024 + 1], "too-large").await;
}

#[tokio::test]
async fn it_serves_a_pipe_as_it_does_a_socket() {
    // What carries a cell's calls may be no socket of this machine.
    let (at, reached) = stand_in(OK, "").await;
    let log: Log = Arc::new(|_| {});
    let proxy = Arc::new(Proxy::before_a_stand_in(Provider::Anthropic, at, &Credential::Token(REAL.into()), log).expect("a proxy"));
    let (mut run, ours) = tokio::io::duplex(1024);
    let request = format!(
        "POST /v1/messages HTTP/1.1\r\nhost: p\r\nauthorization: Bearer {}\r\n{JSON}\r\nconnection: close\r\ncontent-length: {}\r\n\r\n{BODY}",
        proxy.placeholder(),
        BODY.len()
    );
    tokio::spawn(proxy.serve(ours));
    run.write_all(request.as_bytes()).await.expect("sent");
    let mut answer = String::new();
    run.read_to_string(&mut answer).await.expect("an answer");
    assert!(answer.starts_with("HTTP/1.1 200 OK"), "{answer}");
    assert_eq!(reached.lock().expect("lock").len(), 1);
}

#[tokio::test]
async fn a_redirect_is_handed_back_and_not_followed_with_the_sign_in() {
    let away = "HTTP/1.1 307 Temporary Redirect\r\nlocation: http://127.0.0.1:1/elsewhere\r\ncontent-length: 0\r\nconnection: close\r\n\r\n";
    let w = world(Provider::Anthropic, Credential::Token(REAL.into()), away, "").await;
    let answer = send(&w, "POST /v1/messages", &[&w.bearer(), JSON], BODY.as_bytes()).await;
    assert!(answer.starts_with("HTTP/1.1 307") && !answer.contains("location"), "{answer}");
    assert_eq!(w.reached().len(), 1);
}

#[tokio::test]
async fn once_dropped_it_answers_nothing_and_ends_what_was_under_way() {
    let head = "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\n\r\nevent: one\n\n";
    let w = world(Provider::Anthropic, Credential::Token(REAL.into()), head, "event: two\n\n").await;
    let at = w.proxy.address();
    let mut open = TcpStream::connect(at).await.expect("the proxy");
    let request = format!("POST /v1/messages HTTP/1.1\r\nhost: p\r\n{}\r\n{JSON}\r\ncontent-length: {}\r\n\r\n{BODY}", w.bearer(), BODY.len());
    open.write_all(request.as_bytes()).await.expect("sent");
    let (mut got, mut buf) = (Vec::new(), [0u8; 1024]);
    while !String::from_utf8_lossy(&got).contains("event: one") {
        let n = open.read(&mut buf).await.expect("read");
        assert!(n > 0, "the answer began");
        got.extend_from_slice(&buf[..n]);
    }
    drop(w.proxy);
    got.clear();
    // However it ends, it ends, and the rest of the answer never comes.
    let _ = tokio::time::timeout(Duration::from_secs(5), open.read_to_end(&mut got)).await.expect("the connection ends");
    assert!(!String::from_utf8_lossy(&got).contains("event: two"));
    assert!(TcpStream::connect(at).await.is_err(), "the port is closed");
}

#[test]
fn neither_the_sign_in_nor_a_strange_one_gets_out() {
    let log: Log = Arc::new(|_| {});
    let credential = Credential::Token(REAL.into());
    assert!(!format!("{credential:?}").contains("made-up"));
    let proxy = Proxy::new(Provider::Anthropic, &credential, log.clone()).expect("a proxy");
    assert!(!format!("{proxy:?}").contains("made-up") && !format!("{proxy:?}").contains(proxy.placeholder()));
    for bad in ["", "a\r\nx: y", "a b", "\u{e9}"] {
        let why = Proxy::new(Provider::Anthropic, &Credential::Key(bad.into()), log.clone()).expect_err("refused");
        assert!(bad.is_empty() || !why.contains(bad));
    }
    let away = "192.0.2.1:80".parse().expect("an address");
    assert!(Proxy::before_a_stand_in(Provider::Anthropic, away, &credential, log).is_err(), "a stand-in is on loopback alone");
}
