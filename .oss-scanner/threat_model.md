# Threat model

XenoNet maps the Claude Code and Codex sessions on a computer and lets them message each other. It's a desktop app (Electron, `electron/`, and a page, `src/`) over a background service: the `xenonet` binary, built from `crates/` and `adapters/` (a crate per app it reads or drives), which is also the `xenonet` command and XenoNet's MCP servers. `SECURITY.md` says what's in scope and `docs/guide/privacy.md` what XenoNet promises; this file is for the scan.

## What this project does and where untrusted input enters

The service runs as the person's own user and listens on `127.0.0.1` only. Treat these as untrusted:

- **Web pages in the person's browser.** Any page can send requests to `127.0.0.1:47840`. The service answers only its own `Host` (`crates/xenonet-http/src/server.rs`, 421 otherwise, against DNS rebinding) and refuses anything but a `GET` from another origin (403), and every API route takes a credential but the few its rules table marks open (`crates/xenonet-http/src/routes/rules.rs`). The console page runs under a Content-Security-Policy, whether the service serves it to a browser (`crates/xenonet-http/src/static_files.rs`) or Desktop serves it to its window (`electron/lib/static.js`, through `electron/desktop-server.js`), so text from transcripts, actors or other hosts must never become script.
- **Transcripts and other apps' files.** The readers parse files other programs write: Claude Code's and Codex's JSONL transcripts, Codex's state database, OpenCode's SQLite database, Cursor's, Copilot CLI's and Gemini CLI's files, the shared context's pages (`crates/xenonet-sources` and the crates in `adapters/`), and a few other apps' `Info.plist` keys and metadata (`crates/xenonet-adapter/src/observe`). A transcript holds whatever a model or a tool printed, so assume an attacker wrote it.
- **Repositories.** XenoNet runs `git status` on every repo under the projects folder. A cloned repo's config must never make it run a program: the repo's filters are emptied, its hooks pointed at nothing and its fsmonitor turned off (`crates/xenonet-sources/src/git.rs`).
- **Other programs on the same computer.** Any program of this account can read the API's credential (`crates/xenonet-http/src/window_key.rs`), call the HTTP API and the MCP servers, and claim a session's name. The service looks up the process on the other end of each connection and its parents (`crates/xenonet-engine/src/procs.rs`, decided in `crates/xenonet-engine/src/verify.rs`), so one session can't act as another, and requests from under a session can't connect Claude Code and Codex or change standing settings. On Windows and Linux it knows an app by its program's name, not by who signed it, as `docs/guide/privacy.md` says.
- **Actors.** Programs the person allowed (`crates/xenonet-actors`) authenticate with Biscuit grants rooted at the machine, of which XenoNet keeps only the revocation ids, and reach only the sessions and actors their scopes name (default deny).
- **The internet, through the actor gateway.** Off by default. When on, it listens on the computer and the person's tunnel (Tailscale, cloudflared or ngrok) puts it on the internet. It answers only its own address, at `/mcp` and, when the person turns A2A on, at `/a2a` and its public card (`crates/xenonet-service/src/a2a`), only to gateway tokens but for the card, with rate limits (`crates/xenonet-service/src/gateway`). Assume the attacker holds no token, or holds one actor's token and wants more than that actor may do.
- **Other XenoNets, over iroh.** In a network, machines connect to each other directly or through an iroh-relay the network's chain lists ([`xenolib/crates/xenolib-net`](https://github.com/willctl/xenolib/tree/main/crates/xenolib-net)): link/2 carries their feeds, presence and the person's acts, svc/2 the window's reads of another machine's transcripts and stats, and `forward(alpn)` an actor's own protocol (Xenolith's sync/2). Every connection is admitted only from a member's key, and every act is decided at the receiver on its own copies of the chains ([`xenolib/crates/xenolib-authz`](https://github.com/willctl/xenolib/tree/main/crates/xenolib-authz)). Another machine's envelopes, presence and entries are untrusted: they're checked against the chain and capped, and a machine's `agt_` ids must never pass for this machine's or another machine's.
- **Remote actors, through the assistant tunnel.** A paired remote actor reads statuses and counts of the projects it was given, through `crates/xenonet-service/src/assistant_endpoint.rs` and `crates/xenonet-actors/src/assistant`, and must never read transcripts, prompts, paths or credentials.
- **Updates.** Component packages (the Service and Tools archives) are checked against their manifest's SHA-256 before anything is written, and every archive entry is checked before it's extracted (`crates/xenonet-components`).

## Components that matter most / least

Most: anything reachable from a web page or the gateway (`crates/xenonet-http/src/server.rs`, `crates/xenonet-http/src/routes`, `crates/xenonet-service/src/gateway`); what another machine sends ([`xenolib/crates/xenolib-net`](https://github.com/willctl/xenolib/tree/main/crates/xenolib-net)) and the chains, keys and rules it's decided by ([`xenolib/crates/xenolib-log`](https://github.com/willctl/xenolib/tree/main/crates/xenolib-log), [`xenolib/crates/xenolib-keys`](https://github.com/willctl/xenolib/tree/main/crates/xenolib-keys), [`xenolib/crates/xenolib-authz`](https://github.com/willctl/xenolib/tree/main/crates/xenolib-authz)); the checks that tell callers apart (`crates/xenonet-engine/src/verify.rs`, the window key in `crates/xenonet-http/src/window_key.rs`, actor scopes and tokens); the transcript and file readers; the git invocation; the component installer; what XenoNet writes into Claude Code's and Codex's settings (`crates/xenonet-service/src/compose/connect.rs`, with each app's own part in its adapter); and the hook command (`xenonet hook`), which those programs run.

Also in scope: Desktop (`electron/`): its frontend server, which adds the page's secret to the window's own API requests (`electron/desktop-server.js`); what it opens for the service (only apps' links and absolute paths); and the IPC it offers the page. The terminal runs in the service and is reached only over its local socket, by Desktop's connection.

Less: the demo and what only it runs (`crates/xenonet-demo`), and `formal/` and `fuzz/`, which never ship.

## How to exercise it

The image has everything built:

- `target/debug/xenonet serve --demo` runs the service on made-up data (a demo world in a temporary folder) on `127.0.0.1:47841`. Without `--demo` it reads `$HOME`'s real transcript folders, which in the image are empty: write transcripts under `$HOME/.claude/projects/<project>/<session>.jsonl` to feed it. `--dev` adds the dev instance's routes (`/api/dev/simulate`, `/api/dev/capture`).
- `target/debug/xenonet mcp` is the MCP server on stdio; `target/debug/xenonet hook claude` reads a hook's JSON on stdin and posts it to the service;
- `cargo test --workspace` runs the Rust tests, the golden files included. `npm test` runs the page's, Desktop's and the scripts' unit tests.
- The golden files show how the HTTP API and the command (`crates/xenonet-cli/tests/golden/`), the MCP servers (`crates/xenonet-mcp/tests/golden/`) and the actor gateway (`crates/xenonet-service/tests/fixtures/gateway.json`) are called.

## How you rate severity

- **Critical:** running code or reading files as the person, from a web page, the gateway, a remote actor, another host, a repo or a transcript; an update that installs code that doesn't match its manifest.
- **High:** a web page, the gateway, another host or a remote actor reading transcripts, prompts, messages, tokens or files; getting past the `Host` or origin checks; one session or actor acting as another, beyond the limits `SECURITY.md` lists; an actor reaching a session or actor its scopes don't name; changing Claude Code's or Codex's settings, or XenoNet's standing settings, from under a session; writing outside XenoNet's own folders and the settings entries it manages.
- **Medium:** a panic, hang or unbounded memory in the service from a transcript, an envelope from another machine, a gateway request or an MCP message (it runs for days and serves every session); showing more than `docs/guide/privacy.md` says a reader may see, such as a home folder where `~` should show.
- **Low:** what needs a program already running as the same user with no session to impersonate, since that program can read the same files directly.

## Anything to leave alone

- Claude Code, Codex, Electron, Node and the apps XenoNet observes: their bugs belong to their projects.
- Anything that needs administrator rights or physical access.
- That Windows and Linux can't check who signed the program a request comes from: it's documented.
- [Xenolith](https://github.com/willctl/xenolith/blob/main/SECURITY.md) has its own security policy. `scripts/`, `test/` and the demo world's made-up data (`crates/xenonet-state/src/runtime/demo.rs`, `crates/xenonet-actors/src/demo.rs`) are development tools.
