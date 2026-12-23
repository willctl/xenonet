//! The proxy in front of a stand-in for the provider on this machine, to see
//! what a harness's real requests make of the rules before relying on them:
//!
//!   before_a_stand_in <anthropic|openai> <the stand-in's loopback port>
//!
//! It prints the address and the placeholder to give the harness, then a
//! line for each request, until it is stopped. The sign-in it holds is made up.

use std::io::Write as _;
use std::net::{Ipv4Addr, SocketAddr};
use std::sync::Arc;
use xenonet_modelproxy::{Credential, Log, Provider, Proxy};

fn say(line: &str) {
    let _ = writeln!(std::io::stdout(), "{line}");
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<(), String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let provider = match args.first().map(String::as_str) {
        Some("anthropic") => Provider::Anthropic,
        Some("openai") => Provider::OpenAi,
        _ => return Err("name a provider: anthropic or openai".to_owned()),
    };
    let port: u16 = args.get(1).and_then(|p| p.parse().ok()).ok_or("name the stand-in's port")?;
    let log: Log = Arc::new(|line| say(&line.to_string()));
    let proxy = Proxy::before_a_stand_in(provider, SocketAddr::from((Ipv4Addr::LOCALHOST, port)), &Credential::Token("made-up-real-sign-in".to_owned()), log)?;
    let placeholder = proxy.placeholder().to_owned();
    let running = proxy.listen().await.map_err(|e| e.to_string())?;
    say(&format!("http://{} {placeholder}", running.address()));
    std::future::pending::<()>().await;
    Ok(())
}
