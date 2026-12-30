# Spaces and access

Shared context is kept in spaces. The folder itself is this machine's space,
`machine:local`. Every other space has the same layout, in
`spaces/<kind>/<name>/` inside it ([FORMAT.md](../FORMAT.md#spaces)):

| Space | Holds |
| --- | --- |
| `project:<name>` | one project's context |
| `identity:<name>` | what belongs to one identity: an account, a persona |
| `actor:<slug>` | an actor's own notes, such as an always-on agent's |
| `machine:<name>` | one machine's context; `machine:local` is this one |

Every tool takes `space`, and a space you name always wins. Without it, a call
works in this machine's default space: `machine:local` unless `defaultSpace` in
`config.json` names another ([the default space](#the-default-space)), or, for a
token's holder, the first space it may use. `context_start` names the space,
says when it is the machine's default, and lists the others the caller can use.
A note logged to a space that doesn't exist yet starts it; a read never does.
Each space has its own inbox, pages, log, history and curator, and reads in
`machine:local` never reach into `spaces/`.

## The default space

A machine that follows another machine's spaces holds the curator's
`machine:local` under a suffixed address, such as `machine:local~l5goue`, so its
own `machine:local` stays its own. To make calls that name no space work in the
followed one, set it as this machine's default:

```bash
xenolith spaces default machine:local~l5goue
xenolith spaces default            # shows it
xenolith spaces default --clear    # back to machine:local
```

This writes `defaultSpace` in `config.json`, with `defaultSpaceId`, the id of the
space's chain. The command refuses a space this machine neither curates nor
follows, and a running service picks the change up at once: the setting is read
on each call. It applies to every tool over stdio and HTTP, `context_start` and
the start prompt, the session hook, and `xenolith note` (the reply names the
space it went to; the window stays on `machine:local`). `xenolith spaces` marks the default. A default starts
`context_start` with this machine's own rules, not the followed space's copy.

Set it with the command: a `defaultSpace` written by hand, without that id, is
refused. A default is held only while its address still names the chain it was
set for, so a folder planted at a stale address is never the default. A `defaultSpace`
that doesn't parse, or names a space this machine doesn't hold, counts as unset:
calls go to `machine:local`, a note never starts the misnamed space, and
`xenolith doctor` and `context_start` name the problem. If the default's folder
disappears, calls go to `machine:local` and never make it again.

It changes what a call reaches, never who may reach it. A token's holder gets the
default only when one of its scopes names that space exactly, and otherwise
keeps the first space it may use.

Access comes in four levels, each including the ones before it:

| Level | Lets a caller |
| --- | --- |
| read | `context_start`, `context_search`, `context_read` |
| append | `context_log`, and `context_upsert_page` with `mode: "append"` |
| write | `context_upsert_page` with `mode: "replace"` |
| admin | start a space |

The authenticated local client has admin access by default.
Anyone else gets nothing until you grant it:

```bash
xenolith grant actor:hermes ctx:append:by:hermes --days 30
xenolith grant client:phone ctx:read:identity:adal
xenolith revoke actor:hermes
xenolith access
xenolith spaces add project:atlas --identity adal
```

A scope is `ctx:<level>` or `ctx:<level>:<selector>`. A selector is
`key:value` terms that must all hold, joined with `+` inside a scope. `all`
covers every space, and a value may end in `*`. The keys are `project`,
`identity` (an identity's own space and the projects that belong to it),
`machine` and `by` (an actor's own space: `by:<slug>` names the actor). A
subject is `actor:<slug>`, `client:<id>` or `machine:<name>`.
A grant expires (after 30 days unless you say otherwise), `revoke` takes effect
at once, and a grant that names one space exactly starts it. A token reaches
this machine's own space, `machine:local`, only when its grant and its scopes
both name it exactly (`ctx:read:machine:local`): `all` and `machine:*` don't
reach it, since it holds your own notes and the questions you ask in the
window. The same holds for another machine's `machine:local` that this machine
follows (`machine:local~abc234`): it is that machine's owner space, so a token
reaches it only when its grant and its scopes name that address exactly. The policy is `access.json` in Xenolith's config folder, never in the
shared context folder.

Reads return content only: pages, the log, notes not yet filed, and the
top-level `index.md`, `PROTOCOL.md` and `README.md`. The curator's state
(`.curator/`: held changes, journals, audit records, Ask), `.history/`,
`.locks/` and other spaces' folders stay out of reach of every caller, whatever
path it names or a link inside points to.

## Who is local

Every client authenticates, including on loopback. The installer creates an
owner-only credential for the local stdio client and SessionStart hook.
The app configuration contains the executable and arguments. An explicit
`xenolith serve --init` also enrolls a development install. Starting a
client never enrolls it. If its key is missing or invalid, reinstall to
recover. An explicit invalid `XENOLITH_TOKEN` cannot fall back to local access.

| Endpoint | Required access |
| --- | --- |
| `/mcp` | A scoped bearer grant, or the local owner for installation checks |
| `/status`, `/health`, `/api/*` | The local owner or a paired browser session |
| `/ui/` | The sign-in screen and static assets contain no private data |

The service also answers discovery, a nonce challenge and single-use pairing
exchanges before sign-in. A loopback address, proxy header or UI marker grants
no access. `xenolith access local read` limits the enrolled local client.
`xenolith access local none` disables its memory access. Changing this setting
never enables anonymous requests.

## The owner key

### Pair a browser

At startup the service writes a new random key to `runtime/owner.key`,
accessible to the owner and service account. The tray and CLI challenge
the service before sending credentials. Opening the tray window signs
you in. A browser starts at the sign-in screen unless it already has a
session or an authenticated gateway supplies the owner credential.

Open the browser address shown in Settings. On the same computer the
default is `http://127.0.0.1:47850/ui/`. Choose **Settings → Connect a browser → Create one-time code**
in the tray window.
Alternatively run `xenolith pair` on the server as its owner. Paste the code
only into that Xenolith sign-in screen. It grants full owner access, including
approvals, deletion and app enrollment. It works once for five minutes.
Creating another browser code cancels the previous code. Use **Settings →
Sign out** to revoke the session. Bookmark the page URL without credentials.

Sessions last up to 12 hours by default. To allow two weeks, set
`"browserSessionHours": 336` in the server's `config.json` and restart the
service. Use a whole number from 1 to 720 hours. Other values use the default.
The limit starts at pairing. A restart never renews it. Reducing the
limit caps existing sessions when the service starts again.

By default access stays in the current tab and ends on server restart.
On direct HTTPS, select **Stay signed in on this browser** on a trusted
device to keep access across restarts and upgrades. Settings shows the
expiry in your chosen time zone. Browsers paired with a version that kept
sessions only in memory need to pair once after the upgrade. Use a
dedicated hostname for Xenolith. Cookies are shared across HTTPS ports on
the same host.

Sign out to revoke just this session. If a device goes missing, open
**Lost a device?** in Settings and choose **Sign out all browsers**.
This cancels unused browser codes too. App grants are independent.

The service authenticates the remembered session list with a separate
private key. Keep `runtime/browser.key` and `runtime/browser-sessions.json`
in the state directory out of backups and sync. Restoring an old pair of
files could restore a revoked session before it expires. To reset browser
access offline, stop the service and remove both files before starting it.

Keep plain HTTP on loopback. For another computer, use
[direct HTTPS](clients.md#host-without-a-proxy). The service checks its
configured hostname and browser origin. It refuses the local owner header
on HTTPS and keeps `/auth/proof`, `/status` and `/health` on loopback.

If you run your own proxy, keep the browser and MCP routes separate. A proxy must strip consumer-supplied
owner headers and enforce the public host, browser origin and request
source before forwarding a browser request. Never publish an owner header
or put it into a bookmark. A browser code does not work at the MCP endpoint.

Software running with your OS account's file permissions can read your
credentials and Markdown files. Use separate OS accounts for isolation.

## Keys

The service also keeps three keys, made the first time it starts, each in a
file of its own in `keys/` in the state folder, readable by you alone (on
Windows the user who installed the service may read the context key too):

- `context.key` signs what this Xenolith adds to a space when it shares spaces
  with other machines.
- `transport.key` is its own endpoint's key for connections between machines.
  It signs nothing else.
- `owner-signing.key` owns this computer's spaces while no person in XenoNet
  does. The service signs with it only for a request that carries the owner
  key. Any program running as you can read the file, so it counts for less than
  a person's device: it can't share a space into a XenoNet network, and it can
  hand a space only to a person, never to another key.

`/status` names each key's id under `keys`. A key file that can't be read stops
nothing silently: `/status` says so, and Xenolith never makes a new key over it,
since a new key is a new identity to every other machine. Move the file aside
to have a new one made.

## Tokens

A grant does nothing until its subject holds a token. A token is a Biscuit
grant under this Xenolith's token root, `xenolith_grant_` and base64url;
Xenolith keeps only its revocation id and row, and shows a token once:

```bash
xenolith token create actor:hermes --label "Hermes on the server" --days 90
xenolith token create client:phone --scope "ctx:read:project:atlas"
xenolith token revoke tok_1a2b3c4d5e6f
```

A token's scopes default to what its subject is granted when it is made. What
a token may do in a space is the lower of its own scopes and its subject's live
grants there, so a token never reaches past what you granted, and revoking
either one takes effect on connections already open.

- **Over HTTP** a token travels as `Authorization: Bearer`, at `/mcp` only. The
  service acts as an OAuth 2.1 resource server the way MCP's authorization spec
  describes: its metadata is at `/.well-known/oauth-protected-resource`, a
  missing or bad token gets a 401 with a `WWW-Authenticate` challenge, and a
  call the token's scopes can't reach gets a 403 with `insufficient_scope` and
  the scope it needs. A call its scopes reach but its grants don't is refused
  with the same answer whether the space exists or not. A token in a URL is
  refused, and a token at `/status`, `/health`, `/ui` or `/api` gets a 403,
  since those belong to this machine. Missing credentials get a 401 even
  from a local process.

  After 20 bad tokens in a minute from one source, every request with a token
  from it gets a 429 for a minute, and the audit chain records the block. A
  source is the connection's address and, behind a proxy, the client the proxy
  last named (`Forwarded: for=`, `X-Forwarded-For`), so one caller guessing
  through a gateway doesn't lock out the others.

  Behind a proxy, set `"publicUrl"` in `config.json` (such as
  `"https://studio.example/xenolith"`). Forwarded callers then see it in the
  resource metadata and the `WWW-Authenticate` challenge, with the metadata at
  `https://studio.example/.well-known/oauth-protected-resource/xenolith/mcp`
  as RFC 9728 places it. This machine's own callers see the loopback address.
- **Over stdio**, `XENOLITH_TOKEN` in the server's environment makes it work
  as the token's holder, for an actor started on this machine with its own
  token. A token Xenolith doesn't know stops the server from starting.

The secret guard refuses tokens in notes and pages.

## The audit chain

Grants, revocations, tokens, refusals, writes and new spaces each add one JSON
line to `audit/chain.jsonl` in Xenolith's state folder: when, what, who (`you`,
or a token's subject and id), and the space. A write records the note's id and
a hash of what was written, never the text.
Each line carries the SHA-256 of the line before it, so a line changed, removed
or put in between breaks the chain at that point:

```bash
xenolith audit verify
xenolith audit tail 20
```

`verify` names the first line that doesn't follow and exits 1. The chain shows
tampering but can't prevent it: whoever can write the file can rewrite all of
it. Keep the last hash `verify` prints somewhere else to pin it. The curator's
own record of each filed note stays in `.curator/audit/` inside each space.

Each line is on disk before the call it records returns. A line that can't be
written is never silent: the service counts it, `/status` reports "the audit
chain can't be written" and turns degraded, and `xenolith status` says the same
and exits 1:

```bash
xenolith status          # the service's health, and whether the chain holds and can be written
```
