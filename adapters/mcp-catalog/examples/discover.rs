//! What XenoNet's catalog reads of a real MCP server: lists the one a
//! configuration names, as an app's settings have it, and prints what the
//! console would be given. integrations/mcp/interop/run.mjs runs it against
//! the official SDKs' servers.
//!
//! ```sh
//! cargo run -p xenonet-mcp-catalog --example discover -- '{"command":"npx","args":["-y","@modelcontextprotocol/server-everything"]}'
//! ```
#![expect(clippy::print_stdout, clippy::print_stderr, reason = "a developer's probe, run by hand: it prints what it saw")]

#[tokio::main(flavor = "current_thread")]
async fn main() {
    let spec = std::env::args().nth(1).and_then(|s| serde_json::from_str(&s).ok());
    let Some(spec) = spec else {
        eprintln!("give one server's configuration as JSON");
        std::process::exit(2);
    };
    match xenonet_mcp_catalog::catalog::discover(&spec, "0.0.0").await {
        Ok(found) => println!("{found}"),
        Err((name, code)) => {
            println!("{}", serde_json::json!({ "error": name, "code": code }));
            std::process::exit(1);
        }
    }
}
