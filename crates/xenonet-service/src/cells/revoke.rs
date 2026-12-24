//! Revoking a ChatGPT session, from this machine. `codex logout` revokes the
//! refresh token too, but when that fails Codex only logs it through a
//! tracing layer that `logout` never installs, and exits 0, so nothing in a
//! cell could say whether it worked. The request is Codex's own
//! (`login/src/auth/revoke.rs`): a JSON POST of the refresh token, with its
//! type hint and Codex's client id, to OpenAI's revoke endpoint; the answer's
//! status is what is read. The token is in memory for the call alone, and
//! nothing said of a failure holds it.

use xenonet_codex::signin::{CLIENT_ID, ORIGINATOR, REVOKE_URL};

/// How long the revoke may take, as Codex's own.
const TIMEOUT: std::time::Duration = std::time::Duration::from_secs(10);

/// Codex's user agent (`login/src/auth/default_client.rs`): originator,
/// version, then the machine and a terminal word, so a revoke looks like the
/// client the session was made for.
fn user_agent() -> String {
    format!("{ORIGINATOR}/{} ({}; {}) xenonet", super::codex::PIN.version, std::env::consts::OS, std::env::consts::ARCH)
}

/// Revokes the refresh token of a session (`auth.json` text) at OpenAI.
pub fn revoke_session(session: &str) -> Result<(), String> {
    revoke_at(REVOKE_URL, session)
}

/// As `revoke_session`, at `endpoint`.
pub fn revoke_at(endpoint: &str, session: &str) -> Result<(), String> {
    let token = serde_json::from_str::<serde_json::Value>(session)
        .ok()
        .and_then(|v| v.pointer("/tokens/refresh_token").and_then(|t| t.as_str().map(str::to_owned)))
        .filter(|t| !t.is_empty())
        .ok_or("the sign-in holds no refresh token to revoke")?;
    let body = serde_json::json!({ "token": token, "token_type_hint": "refresh_token", "client_id": CLIENT_ID });
    let endpoint = endpoint.to_owned();
    // A runtime of its own on its own thread: this is called from the service's threads and from inside its runtime.
    std::thread::scope(|scope| {
        scope
            .spawn(|| {
                let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().map_err(|e| e.to_string())?;
                rt.block_on(async {
                    // Makes the TLS provider reqwest needs here, as the other requests of the service do.
                    let _ = xenonet_os::net::client();
                    let client = reqwest::Client::builder().redirect(reqwest::redirect::Policy::none()).timeout(TIMEOUT).build().map_err(|e| e.to_string())?;
                    let answer = client
                        .post(&endpoint)
                        .header("content-type", "application/json")
                        .header("originator", ORIGINATOR)
                        .header("user-agent", user_agent())
                        .body(body.to_string())
                        .send()
                        .await
                        .map_err(|e| format!("OpenAI could not be reached ({})", if e.is_timeout() { "it timed out" } else { "no answer" }))?;
                    let status = answer.status();
                    if status.is_success() {
                        Ok(())
                    } else {
                        Err(format!("OpenAI answered {status} to the revoke"))
                    }
                })
            })
            .join()
            .unwrap_or_else(|_| Err("the revoke stopped unexpectedly".to_owned()))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpListener;

    /// A server that answers one request with `status` and gives back the body it was sent.
    fn serve(status: &'static str) -> (String, std::thread::JoinHandle<String>) {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let url = format!("http://{}/oauth/revoke", listener.local_addr().expect("addr"));
        let handle = std::thread::spawn(move || {
            let (mut s, _) = listener.accept().expect("accept");
            let mut got = Vec::new();
            let mut buf = [0u8; 4096];
            loop {
                let n = s.read(&mut buf).expect("read");
                got.extend_from_slice(&buf[..n]);
                let text = String::from_utf8_lossy(&got).into_owned();
                if let Some(at) = text.find("\r\n\r\n") {
                    let want = text.lines().find_map(|l| l.to_lowercase().strip_prefix("content-length:").and_then(|v| v.trim().parse::<usize>().ok())).unwrap_or(0);
                    if got.len() >= at + 4 + want || n == 0 {
                        break;
                    }
                }
                if n == 0 {
                    break;
                }
            }
            let text = String::from_utf8_lossy(&got).into_owned();
            let _ = write!(s, "HTTP/1.1 {status}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
            text
        });
        (url, handle)
    }

    const SESSION: &str = "{\"auth_mode\":\"chatgpt\",\"tokens\":{\"refresh_token\":\"made-up-refresh-token-0123\",\"access_token\":\"made-up-access\"}}";

    #[test]
    fn the_refresh_token_is_posted_with_its_hint_and_codexs_client_id_and_a_2xx_is_a_revoke() {
        let (url, seen) = serve("200 OK");
        assert_eq!(revoke_at(&url, SESSION), Ok(()));
        let request = seen.join().expect("server");
        assert!(request.starts_with("POST /oauth/revoke "), "{request}");
        let body: serde_json::Value = serde_json::from_str(request.split("\r\n\r\n").nth(1).unwrap_or_default()).expect("json body");
        assert_eq!(body, serde_json::json!({ "token": "made-up-refresh-token-0123", "token_type_hint": "refresh_token", "client_id": "app_EMoamEEZ73f0CkXaXp7hrann" }));
        assert!(!request.to_lowercase().contains("authorization"), "{request}");
        // Codex's own form (originator, version, the machine, a terminal word), so OpenAI sees what it sees of Codex.
        let agent = request.lines().find_map(|l| l.to_lowercase().strip_prefix("user-agent:").map(|v| v.trim().to_owned())).expect("a user agent");
        assert!(agent.starts_with(&format!("codex_cli_rs/{} (", super::super::codex::PIN.version)) && agent.contains("; ") && agent.contains(") "), "{agent}");
        // The request a real `codex logout` made (the probe's), field for field.
        let contract: serde_json::Value = serde_json::from_str(include_str!("../../../../integrations/openai/contract/sign-in.json")).expect("the contract");
        let theirs = &contract["signIn"]["logout"]["revoke"];
        assert_eq!((&theirs["method"], &theirs["path"], &theirs["type"]), (&"POST".into(), &"/oauth/revoke".into(), &"application/json".into()));
        assert_eq!((&theirs["fields"]["token_type_hint"], &theirs["fields"]["client_id"]), (&body["token_type_hint"], &body["client_id"]));
        assert_eq!(theirs["fields"].as_object().map(|f| f.keys().collect::<Vec<_>>()), body.as_object().map(|f| f.keys().collect::<Vec<_>>()));
        let originator = request.lines().find_map(|l| l.to_lowercase().strip_prefix("originator:").map(|v| v.trim().to_owned()));
        assert_eq!(originator.as_deref(), theirs["originator"].as_str());
        assert!(theirs["userAgent"].as_str().is_some_and(|a| a.starts_with("codex_cli_rs/<version> (")));
        assert!(contract["addresses"].as_array().is_some_and(|a| a.contains(&REVOKE_URL.into())));
    }

    #[test]
    fn a_refusal_a_missing_token_and_a_server_that_is_not_there_are_failures_with_no_token_in_their_words() {
        let (url, seen) = serve("400 Bad Request");
        let why = revoke_at(&url, SESSION).expect_err("refused");
        let _ = seen.join();
        assert!(why.contains("400") && !why.contains("made-up"), "{why}");
        let why = revoke_at("http://127.0.0.1:1/oauth/revoke", SESSION).expect_err("unreachable");
        assert!(why.contains("could not be reached") && !why.contains("made-up"), "{why}");
        assert!(revoke_at("http://127.0.0.1:1/x", "{}").expect_err("no token").contains("no refresh token"));
        assert!(revoke_at("http://127.0.0.1:1/x", "not json").is_err());
    }
}
