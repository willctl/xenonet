# Security

Xenolith is for a trusted local machine. The HTTP service binds to loopback and rejects other Hosts and unrelated browser origins. It does not authenticate OS users.

## Who Xenolith trusts

- **Local is any process on this machine.** A request without a token is local when it reaches the loopback port directly, names a loopback Host and carries no `Forwarded`, `X-Forwarded-*` or `Via` header. Local callers get what `access.json` says for `"local"`, admin by default. That includes your agents, other apps, and other OS accounts on the machine.
- **Tokens scope remote access and other apps' access.** They do not separate your own agents from each other: an agent that runs as you can read anything you can.
- **Remote clients** use [a private profile](README.md#use-a-remote-xenolith-from-a-hook-or-desktop-app) with one HTTPS endpoint and one bearer token. Anyone who can read that file can use its grant. Trust the server and the TLS proxy with the token, calls and replies. The client ignores curl settings files, refuses redirects and never falls back to local access. SessionStart sends only a fixed request for context. The server checks the grant on each call.
- **Sync between machines is not HTTP.** It runs on `xenolith/sync/2` over QUIC, on Xenolith's own endpoint or XenoNet's, and admits only the endpoints and keys a space's chain shares it with, each proven by a signed hello bound to the connection ([docs/sync-design.md](docs/sync-design.md)). `/status`, `/ui` and `/api` take local requests only and never a token. `/health` is open and says nothing private.
- **A plain tunnel looks local.** A forwarder that adds none of those headers (`ssh -L`, socat, a TCP tunnel) is indistinguishable from a local process. If anyone reaches the port that way, run `xenolith access local none` and give each client its own token ([README](README.md#who-is-local)).
- **Decisions need the owner key.** Approving a held change or a proposal, Undo, Revert, the approvals setting and Forget need the key the service writes to `runtime/owner.key` in its state folder at each start, readable by the owner alone. The tray opens the window with it; `xenolith held approve` reads it. The audit chain records each decision with who made it (`owner` or `cli`), and refused attempts. An approver never approves a change made from its own note.
- **What the owner key guarantees, and no more:** a decision needs an explicit read of an owner-only file, which the audit chain records. A sandboxed agent that can't read the state folder can't approve. An agent running unsandboxed as the user can read the file, as it can every file of the user's.
- **Guessing tokens is slow.** After 20 bad tokens in a minute from one source, requests with a token from it get 429 for a minute.
- **Private files stay private on every OS.** `access.json`, the token roots' certificates, the owner key, the keys in `keys/` and XenoNet's grant are created exclusively with owner-only permissions (mode 0600, or a protected Windows DACL that adds only SYSTEM and, where it must read them, the service account or the installing user), then renamed into place.
- **The audit chain is synced to disk line by line.** A line that can't be written makes `/status` degraded and `xenolith status` exit 1.
- The window's `X-Xenolith` header stops cross-site browser requests. It is not a password.

Do not use this service to isolate mutually untrusted users.

## Data and model access

The shared context folder (pages, history, inbox), the request records and the vector cache are local files. Protect their permissions and backups. The secret detector is a best-effort guard, not a guarantee that every credential or personal detail will be recognized.

What a local app marks as the person's own words (`source: user`) can change their preferences without an OK, with Undo in the window. Notes from other machines and tokens can't. Code sets aside any change that removes, weakens or contradicts a safeguard on a preference page (`Ask before deleting ...`, `Never store secrets ...`) unless the person made it in the window or the terminal. It goes by wording, so a safeguard put unusually rests on the curator's instructions alone. A session that was itself misled can still change other preferences.

Content that an app marks as `external` (a web page, an email, a document) is filed on its own and may only state facts. Code keeps instructions, new links and preference changes from it off the pages and out of the log, without asking anyone; the note itself stays, marked. The checks are patterns over text, so a cleverly worded instruction can pass them, and content an app doesn't mark as external isn't checked this way.

The curator and Ask send selected content to the configured model through its CLI (Claude Code or Codex), with your own sign-in to it. Without a chosen model, that is Anthropic, or OpenAI when only Codex can run; `claudePath` or `codexPath` set to `off` in `config.json`'s `curator` rules one out. Optional embeddings send page sections and queries to OpenRouter. Enable external processing only when that is appropriate for the data. Provider retention settings are requests to the provider, not a local confidentiality boundary.

Notes and saved change records are untrusted input. Paths from those records must remain inside the shared context folder. Links and Windows reparse points below the configured folder are refused by the audited storage paths. The configured root itself may be a link. These checks do not defend against a process with write access racing filesystem changes, or against hard links created by the owner.

Automatic approval applies flagged curator changes. Choose manual approval when changes should wait for review. The server stamps each note with who sent it (`by`: the MCP client on this machine, or a token's subject), and only the owner's own notes, made with the owner key, may have the source `user` that holds and forget requests trust. A process that can write the shared context folder directly can still forge a note file; the folder's permissions are that boundary.

## Development and publication

Use synthetic data and an isolated server for verification. Never test against an installed service or a private shared context folder. Keep generated artifacts, machine reports, credentials and local evaluation questions out of Git.

The public Git identity is `Will <will@willctl.com>` (the check also takes the name `willctl` with that address). Configure it locally, and run `node scripts/check-public.mjs` in this folder before publishing. Local private blocked terms may be stored in `.git/privacy-blocked.json`; never commit that file. The checks reduce accidental disclosure but do not prove anonymity.

See [the audit](docs/security-audit.md) for verified fixes, dependency warnings and remaining work. Report a suspected vulnerability through GitHub private vulnerability reporting when available; do not put secrets in a public issue.
