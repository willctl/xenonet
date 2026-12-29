# Xenolith

![Xenolith — Shared memory for AI agents](docs/showcase/xenolith.svg)

**Save a decision in Claude Code. Ask Codex why you made it.** Xenolith
keeps the decision, the reasoning behind it and the next step in a space
both agents can use, even when they run on different machines.

[Watch the 32-second example](docs/showcase/xenolith-demo.mp4) ·
[Install Xenolith](#install-upgrade-uninstall) ·
[Connect a remote client](#use-a-remote-xenolith-from-a-hook-or-desktop-app) ·
[Security](SECURITY.md) · [Audit findings](docs/security-audit.md)

## How a project moves between sessions

1. **Record what matters.** Ask an agent to save a decision, a preference or
   an open question. Its `context_log` call writes a searchable note to the
   inbox. For example, “We switched to weekly posts so we have time to
   verify trail conditions. Check the lake trail bridge before publishing.”
2. **Organize the record.** The [curator](#the-curator) uses Claude Code or
   the Codex CLI to file notes into linked Markdown pages and an activity
   log. You can read the files in any editor or review proposed changes in
   the Xenolith window with manual approval enabled.
3. **Continue in another app.** A connected agent calls `context_start` to
   load preferences, recent activity and relevant pages. Ask “Why did we
   switch to weekly posts?” and it can search the note even while it waits
   for filing. In the window, [Search](#search) finds the text directly
   and [Ask](#ask-agentic-search) gives an answer with sources.

## Choose how to connect

| Where you work | How to set it up |
| --- | --- |
| Several apps on one computer | [Install locally](#install-upgrade-uninstall). The installer connects Claude Code, Claude Desktop, Codex and ChatGPT Desktop. Other MCP clients can use the [same tools](#tools). |
| A desktop app or hook that should use a central server | [Connect over HTTPS](#use-a-remote-xenolith-from-a-hook-or-desktop-app) with a separate token for each client. The client needs no local service or copy of the space. |
| Two machines that each need a local copy | [Sync selected spaces](#sync-between-machines). Each machine can read its copy and add notes. One curator files them for both. |

[Spaces](#spaces-and-access) keep projects, identities, agents and machines
separate. Give a remote client access to just the spaces and actions it
needs. The local HTTP service assumes a trusted machine and does not
isolate OS accounts. Read [Security](SECURITY.md) before sharing a machine
or enabling external model calls.

### What a hook sends

The session hook supplies instructions and preferences. The
[remote hook](#use-a-remote-xenolith-from-a-hook-or-desktop-app) sends no
session event or transcript to the server. Agents use the [MCP tools](#tools)
to request context and save notes. A read-only client can look up a decision
but cannot add a note. [Revoke its token](#tokens) to disconnect it.

Xenolith runs independently of [XenoNet](#with-xenonet-optional). The
[folder format](FORMAT.md) describes the files for other readers.

## Install, upgrade, uninstall

### With one command

The installer downloads the latest published release. For features on
`main`, check that your release includes the command you need.

On macOS and Linux, run the following in a terminal.

```bash
curl -fsSL https://raw.githubusercontent.com/willctl/xenonet/main/xenolith/install.sh | sh
```

On Windows, open PowerShell outside Claude Desktop or ChatGPT Desktop.

```powershell
irm https://raw.githubusercontent.com/willctl/xenonet/main/xenolith/install.ps1 | iex
```

Both installers verify the download against the release’s `SHA256SUMS`. Windows asks for permission once, the first time, to register the
service. After that, on any system:

```bash
xenolith update            # --check only says whether there is a newer one
```

An update keeps your settings, and a `--no-approve` you installed with, until you install with
`--approve`. It never goes back to an older version. The apps keep working through it: their
hooks call one program at one path, which is replaced in place, and a session that is open keeps
the plugin it started with. Codex and ChatGPT ask you to approve Xenolith's hooks once; they are in
`~/.codex/hooks.json`, which updates leave as you approved it. If an app can't be connected, the others still are, and the installer
says which one and why. `xenolith doctor` says whether each app still has Xenolith, and
`xenolith update --reinstall` connects them again.

### From a release archive

Releases are tagged `xenolith-v<version>`, such as `xenolith-v1.9.0`, on
[XenoNet's releases page](https://github.com/willctl/xenonet/releases). Each
has one archive per machine and a `SHA256SUMS` file:

| Machine | Archive |
| --- | --- |
| Mac with Apple silicon | `xenolith-<version>-darwin-arm64.tar.gz` |
| Mac with an Intel processor | `xenolith-<version>-darwin-x64.tar.gz` |
| Linux x64 | `xenolith-<version>-linux-x64.tar.gz` |
| Windows x64 | `xenolith-<version>-win32-x64.zip` |

An archive holds one folder with `xenolith`, `xenolith-service`, `xenolith-tray`, the window's
files (`ui/`), the tray icons (`icons/`), this README, `LICENSE` and
`SECURITY.md`. The plugin, the marketplaces and the protocol are built into
`xenolith`. The machine needs no Rust, Node or checkout. Unpack it anywhere and
run the installer from the unpacked folder:

```bash
tar -xzf xenolith-1.9.0-darwin-arm64.tar.gz
cd xenolith-1.9.0-darwin-arm64
./xenolith install
```

On Windows, in a normal terminal: `tar -xf xenolith-1.9.0-win32-x64.zip`,
then `xenolith.exe install` in the unpacked folder. The installer copies the
programs into Xenolith's own folders, so you can delete the download
afterwards. Each release's notes, in [docs/releases/](docs/releases/), give the
steps for each OS: checking `SHA256SUMS`, what macOS needs when a browser
downloaded the archive, and the libraries the tray needs on Linux.

### From source

```bash
npm install
npm run install-local
npm run uninstall-local
```

`install-local` runs `npm run package`, which builds the payload into
`dist/package`: the window, the icons and the Rust programs. It builds the
programs with `cargo build --release --workspace` when cargo is installed, and
otherwise uses the ones already in `rust/target/release`. Then it runs
`xenolith install` from `dist/package`. A release archive holds the same
payload, built as [AGENTS.md](AGENTS.md#releases) describes.

### Upgrades and options

The install is idempotent. Running it again, or a later release's installer,
upgrades in place and never touches what the shared context holds. The options
are `--wiki-dir <path>`, `--port N`, `--no-approve` and `--approve` (after `--` with
`npm run install-local`). With `--no-approve`, Codex, ChatGPT and Claude Code
ask before each Xenolith tool call.

By default the `xenolith` tools run without asking. The installer sets
`default_tools_approval_mode = "approve"` in `~/.codex/config.toml`, and adds the
`permissions.allow` entries `mcp__plugin_xenolith_xenolith` and
`mcp__xenolith` to `~/.claude/settings.json`. Without those entries, Claude
Code denies the tools outright in `claude -p` sessions. The installer ends with a
self-test of
the server over stdio and HTTP, and of the hook under every shell the apps use.

**On Windows, run it from a normal terminal** (Win+R, `cmd`), not from the
terminal inside the Claude desktop app, the ChatGPT desktop app or the Store
version of PowerShell. Those are app packages. Windows redirects what they
create under `AppData` into the app's private storage
(`%LOCALAPPDATA%\Packages\<app>\LocalCache`), where the service, the tray at
sign-in and the other apps never see it. The installer detects an app package
and stops before changing anything.

`xenolith uninstall` (or `npm run uninstall-local`) stops the tray and removes its
start-at-sign-in entries, the plugin and marketplaces, the Claude desktop entry,
the instruction blocks and the approval settings. It leaves the shared context folder, the
programs, `config.json` and the curator's Codex sign-in in place.

The curator needs Claude Code or Codex signed in on this computer, and nothing
else: it finds them by itself (see [Agents](#agents)). The installer says which
it found. With neither, notes wait in the inbox, where you can see them, and
`xenolith sign-in claude` (or `codex`) starts it.

### From 1.x to 2.0

2.0 keeps who may use each space in a chain per space, in its state folder, and
writes a signed `xenolith-space.json` into each space folder it curates
([FORMAT.md](FORMAT.md)). On a folder and state folder 1.x left, it does none of
that until you ask. Until then the service reads and writes the folder as 1.x
did, and `xenolith status` and `xenolith doctor` say the upgrade is waiting.

```bash
xenolith upgrade          # a dry run: what it would found, move aside, mark and bind
xenolith upgrade --run    # do it (the service must be running)
xenolith upgrade --undo   # take back exactly what --run did
```

`--run` moves the copies of spaces this machine followed from another under 1.x
into `1x-copies/` in the state folder, kept. It founds a chain for each space
this machine curates and writes its marker. It records each change in
`upgrade.json` in the state folder before making it. `--undo` takes back those
changes and nothing else, and works with the service stopped. 2.0 never deletes
a 1.x file: `xenolith doctor` lists them, with any notes that never reached
their curator, for you to delete once you no longer want a way back to 1.x. A
folder 2.0 makes itself, where nothing was before, is upgraded from the start.
Tokens made by 1.x don't work in 2.0: make each client's again with
`xenolith token create` once the 2.0 service runs ([Tokens](#tokens)).

**Machines that synced under 1.x.** 1.x and 2.0 don't sync with each other,
so move every machine in one sitting:

1. On each machine that followed spaces from another, with 1.x still
   running, run `xenolith sync` until `xenolith sync status` shows nothing
   waiting. Then stop 1.x's service and curator on every machine.
2. With Xenolith stopped, copy the shared context folder, the config folder
   and the state folder ([What goes where](#what-goes-where)), and keep the
   1.10.0 archive.
3. Install 2.0 on every machine. Run `xenolith upgrade`, read what it would
   do, then `xenolith upgrade --run`: on the machine that curates the spaces
   first, then on the others. A machine that followed a space keeps its 1.x
   copy in `1x-copies/`; the space comes back by the join below.
4. Let the other machines reach the curating one: UDP 47851 open to them
   (or the port `sync.bind` names), or a relay in `sync.relays` when they
   are on other networks.
5. On the curating machine, `xenolith invite <space>... --level write`. On
   each other machine, within ten minutes, run the `xenolith join` line it
   printed and type the code. Check that the owner and the "founded as"
   hashes `join` prints are the ones `invite` printed.
6. `xenolith sync status` on both shows the space's members connected.

To go back to 1.x, in this order: run `xenolith upgrade --undo` on each
machine while 2.0 is still installed (it needs 2.0's manifest), stop 2.0,
restore the config and state folders from the copy, and install 1.10.0
again from its archive on every machine. 2.0 files the notes it takes into
the folder's inbox as 1.x does, so no note is left only in 2.0's state.

## The service

The installer registers a per-machine service that serves Streamable HTTP on
`http://127.0.0.1:47850/mcp`. Installed apps use authenticated stdio. The service handles
the tray, browser and HTTP clients.

- **Windows:** the service `Xenolith` runs `xenolith-service service`, which hosts the
  HTTP server in that one process. It starts at boot and runs as the virtual
  account `NT SERVICE\Xenolith`. That account's only rights are Modify on the
  shared context folder, the logs and the state folder (the audit chain and the [owner
  key](#the-owner-key)), and Read on `%APPDATA%\Xenolith` and
  `%LOCALAPPDATA%\Xenolith`. Registering the service takes one UAC prompt the
  first time, because the installer starts `xenolith install-service`
  elevated. `xenolith uninstall-service`, run elevated, removes it.

  Upgrades need no admin rights. An install renames the running program aside
  and puts the new one in place. The service notices the change by file
  identity and stops with an error code. The Service Control Manager's recovery
  action (restart after 2 s, 5 s, 30 s) then starts the new build.

  `install-service` also adds one ACE to the security descriptor of this service
  alone: `(A;;RPWPLC;;;<your SID>)`. It lets your account, and only yours, start
  and stop the service and query its status, so the tray can restart it. The service logs to
  `%LOCALAPPDATA%\Xenolith\logs\service.log`.
- **macOS:** LaunchAgents `dev.xenolith.server` and `dev.xenolith.curator` in
  `~/Library/LaunchAgents`, running `xenolith-service` as you, and the tray's login item
  `dev.xenolith.tray`. An install over one that used the earlier
  `dev.xenonet.xenolith.*` labels stops and removes those first, the tray's
  before any other, so two trays or two servers never run at once.
- **Linux:** systemd user units `xenolith.service` and
  `xenolith-curator.service`, running as you (`loginctl enable-linger` keeps
  them up while you are signed out).

On macOS and Linux the server runs with `--exit-on-upgrade`, so an install
restarts it the same way. The HTTP endpoints refuse any Host other than
`127.0.0.1` or `localhost`, and any cross-origin browser request, so web pages
cannot reach them, even through DNS rebinding.

## Tools

| Tool | What it does |
| --- | --- |
| `context_start` | the rules in short, the user's preferences, the pages related to `topic`, notes not yet filed, the last things that happened (a line each), and what there is to search for. About 1,200 tokens on a folder of 200 pages: everything else is named with the call that opens it |
| `context_search` | BM25 search over sections: each page's intro and its `##` and `###` sections, each log entry, and each note, plus the page's `aliases`. Results cite the section that matched. Filters: `scope` (`all`, `pages`, `log`, `notes`), `since` and `until` dates, and `app`. `queries` takes up to 5 other wordings, searched together and fused by reciprocal rank. With hybrid search on, results also rank by meaning (see Search) |
| `context_read` | a page, a log day, a note (`note:<id>`, pending or filed, with what the curator did with it), or a file under `pages/`, `log/` or `inbox/`, or `index.md`, `PROTOCOL.md` or `README.md`. Never `.curator/`, `.history/`, `.locks/` or `spaces/`. `slug#section` (or `section`) returns one section with the page's header line |
| `context_log` | save a decision, outcome, preference or next step with its `source`. The curator files the note later |
| `context_upsert_page` | submit an addition or replacement for one page (`append` or `replace`) for the curator to review |

Both write tools take an optional
`idempotency_key`. Without one, the server stores the same note (same app, title
and text) only once per day. Since v1.4 they also take an optional `source`:

- `user`: the user said it.
- `observed`: the app checked it.
- `external`: a web page, an email, a document or another tool's output.
- `agent`: the app's own conclusion. This is the default.

The server stamps each note with who sent it, as `by`: `local:<MCP client>`
for a process on this machine, or a token's subject (`actor:hermes`,
`machine:laptop`). The caller's `source` never says who it is. From an app,
`user` is recorded as `agent`. Only your own notes carry `user`: those you
leave with `xenolith note "<title>" [--body <text>] [--page <slug>]`
(`by: cli`) or through the window with the [owner key](#the-owner-key)
(`by: owner`), such as Revert's request to undo a change. A note file that
claims `user` without that stamp counts as `agent`.

Read results turn remote images into plain links, so no app fetches a URL from
the shared context without someone clicking it. `writeMode: "direct"` in `config.json`
restores the v1.1 behavior: immediate deterministic page and log writes, and no
curator.

### Pages as resources, and the start prompt

Every page a caller may read is also an MCP resource,
`xenolith://<kind>/<name>/pages/<slug>` (`xenolith://machine/local/pages/atlas`
is this machine's page `atlas`), read as Markdown. A client can list them, read
one, and over stdio subscribe to one: it then gets
`notifications/resources/updated` when the page changes and
`notifications/resources/list_changed` when pages come or go in its spaces. The
HTTP service is stateless and offers no subscriptions. A page the caller may
not read is "not found", like one that doesn't exist.

The `start` prompt (arguments `app`, `topic`, `space`) is what `context_start`
returns. Clients that put a prompt in front of a conversation can use it in
place of the tool call. The read-only server that Ask uses offers tools only.

## Spaces and access

Shared context is kept in spaces. The folder itself is this machine's space,
`machine:local`. Every other space has the same layout, in
`spaces/<kind>/<name>/` inside it ([FORMAT.md](FORMAT.md#spaces)):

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

### The default space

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

### Who is local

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

### The owner key

At startup the service writes a new random key to `runtime/owner.key`,
accessible to the owner and service account. The tray and CLI challenge
the service before sending credentials. Opening the tray window signs
you in. A browser starts at the sign-in screen unless it already has a
session or an authenticated gateway supplies the owner credential.

To connect a browser on Windows, macOS or Linux, open the trusted Xenolith
address, then choose **Settings → Connect a browser** in the tray window.
Alternatively run `xenolith pair` on the server as its owner. Paste the code
only into that Xenolith sign-in screen. It grants full owner access, including
approvals, deletion and app enrollment. It works once for five minutes.
Creating another browser code cancels the previous code. Use **Settings →
Sign out of this tab** to revoke the session. It also expires after 12 hours
or a service restart. Bookmark the page URL without any credentials.

Keep the listener on loopback. Use HTTPS for remote clients. Keep the
browser and MCP routes separate. A proxy must strip consumer-supplied
owner headers and enforce the public host, browser origin and request
source before forwarding a browser request. Never publish an owner header
or put it into a bookmark. A browser code does not work at the MCP endpoint.

Software running with your OS account's file permissions can read your
credentials and Markdown files. Use separate OS accounts for isolation.

### Keys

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

### Tokens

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

### Use a remote Xenolith from a hook or desktop app

The pairing commands below require a build newer than 2.5.0. The release
archives for 2.5.0 support the manual token workflow further down.

**On a new computer** extract the archive for your OS. Run the included
`xenolith` executable directly (`./xenolith` on macOS and Linux,
`.\xenolith.exe` in PowerShell). Use a stable folder. Skip the local
installer when this computer should only connect to another server.

1. In an authenticated window on the server, open **Settings → Connect an app**.
2. Run `xenolith remote connect https://memory.example/mcp` on the new
   computer, replacing the example with your trusted MCP endpoint.
3. Choose **Read only** or **Read and save notes**. Both options cover the
   server's own memory. Use the manual workflow for a project or other space.
4. Paste the one-time app code at the prompt. Save the printed token ID for
   `xenolith token revoke <id>` on the server. The code expires in five
   minutes and the resulting grant lasts up to 30 days.
5. Set the app's MCP command to `xenolith remote serve` and its SessionStart
   command to `xenolith remote hook`. Use the full executable path. The
   command refuses to overwrite a profile. Use a dedicated
   `XENOLITH_CONFIG_DIR` for each app and set it in both commands.

**Manual setup and server configuration**

Run Xenolith on a trusted machine. Give each client its own grant. The
client needs the `xenolith` executable and curl 7.84 or later. It needs no
local service or copy of the shared context.

**On the server**, keep the service on loopback. In a dedicated HTTPS
virtual host with a certificate your clients trust, forward only the exact
MCP path. For example, inside an nginx TLS server block:

```nginx
location = /mcp {
    proxy_set_header Host $proxy_host;
    proxy_set_header Forwarded "";
    proxy_set_header X-Forwarded-For $remote_addr;
    proxy_pass http://127.0.0.1:47850/mcp;
}
location / { return 404; }
```

The proxy must set the forwarding header itself on every request. Otherwise
the service must receive the proxy headers even on loopback. Keep Authorization and request
bodies out of logs. Set `publicUrl` to `https://memory.example` in the
server's config and restart it. Before issuing a token, check that
`curl -i -X POST https://memory.example/mcp` gets 401 and that
`/api`, `/ui` and `/status` get 404 from the proxy.

For a client that reads and sends notes to an existing project, run
`xenolith grant client:desk ctx:append:project:atlas` on the server.
Use `ctx:read:project:atlas` instead for a reader. Access to the server's
own memory needs an explicit scope such as `ctx:append:machine:local`.

**On the client**, pipe the token from a trusted source. For example, with
SSH access to the server, run the following in a shell:

```sh
ssh memory.example xenolith token create client:desk --days 30 |
  xenolith remote configure https://memory.example/mcp
xenolith remote hook
```

Save the token ID printed on stderr for revocation. The URL and token go
together in an owner-only `remote.json` in Xenolith's config directory.
Use a separate `XENOLITH_CONFIG_DIR` for each profile, set the same way
for configuration, the hook and the app. Any process running as you can
read the token. Keep it out of app settings, shell arguments and Git.

Replace the app's local Xenolith MCP entry with this stdio entry, using
the full executable path if needed:

```json
{ "command": "xenolith", "args": ["remote", "serve"] }
```

Use `xenolith remote hook` for SessionStart. The hook asks for preferences
in the first space the token can read. It sends no event or transcript.
The optional Stop reminder stays local. The installer still sets up local
connections, so check the commands after reinstalling.

Restart the app and call `context_start` to check the space. A failed
connection ends the remote server process. The hook returns a short
reminder instead. Neither reads a local wiki. To rotate, repeat the pipe,
restart the app and run `xenolith token revoke <old-id>` on the server.
To disconnect, revoke the token, remove the entries and delete the profile.

### Give workers automatic project access

For a trusted Claude Code or Codex client, choose **Settings → Connect an app →
Pair with automatic projects** once per client profile. This grants the parent
read and note access to machine memory and permission to manage all automatic
project spaces. A normal app or worker code cannot do that. Use
`xenolith remote connect https://memory.example/mcp` in a fresh profile.
Use the same profile for the plugin and its hooks. Plain `xenolith serve`
and `xenolith hook` recognize this pairing. Restart the app after pairing.

For a manual MCP registration, use `xenolith remote serve` from the working
directory of the repository. Claude Code also needs the plugin's PreToolUse
hook, or a command hook matching its Xenolith tools that runs
`xenolith remote hook role`. Codex supplies role information with the call.
These integrations require CLI versions that supply the relevant metadata.
Missing role evidence refuses access. Other MCP clients should use ordinary
app pairing. The service still checks a signed grant on each delegated call.

- The parent keeps personal memory. Use `space: "project:current"` for
  project searches and notes. Save a durable project decision there once.
  Personal notes stay private unless the parent deliberately copies them.
  An empty project starts without any previous machine history.
- Tell a worker its task and that it may search this project's memory.
  Workers can search and read on demand. They return findings to the parent
  and cannot save notes or select machine memory. Deeper workers use the
  same ceiling. A workspace without Git gives workers no access.
- The first project call resolves the local Git origin. HTTPS and SSH
  spellings of the same repository share a space. With no supported origin,
  linked worktrees share the canonical Git common directory on this device.
  Only a digest of the repository identifier is sent. A changed origin can
  select a different space on the next connection. The project key is a
  routing hint, not proof of repository ownership.
- The client obtains a ten-minute grant on first use and renews on demand
  within the parent pairing's lifetime. It releases grants on clean shutdown.
  Revoking the parent invalidates its workers. A crashed client leaves a
  grant valid until expiry or revocation.
- **Trust boundary.** Use automatic pairing only in trusted workspaces.
  A process with access to the parent account can change Git configuration,
  call the broker directly or read parent credentials. CLI role metadata and
  hook files do not isolate arbitrary shell commands. For untrusted code,
  use an isolated OS account or sandbox with only a project reader. Keep
  parent credentials, transcripts and other MCP channels out of that account.

**History → Sessions → Delegation overhead** groups tool activity by
conversation. It counts parent and worker calls, repeated searches in each
space and response characters. Setup covers project selection and grant
acquisition at the client. Server time covers tool work. Neither measures
model processing. Workers never submit their transcript for this report.

### Recover project history without copying personal notes

The running curator checks for page changes once a minute. It builds a
private index from the current machine library, including pages that predate
automatic projects. Project names need support from a GitHub, GitLab or
Bitbucket repository URL and a matching page or project component. The
longest matching name wins. Ambiguous forks, conflicting links, preferences,
outside material, explicitly private pages and ended pages stay out. Local
repositories without a matching origin can still use their own project notes.

- The parent can search earlier work with `context_search` and space
  `project:history`. This uses the parent's existing machine permission.
  Read the original page in `machine:local`. Keep these results private.
- Use `project:current` for facts intended for workers. The curator never
  copies private pages, summaries or snippets there. For automatic grants,
  project startup and empty overview searches can show a short list of
  recurring technologies. Each comes from a fixed vocabulary and needs two
  distinct page bodies. These topics describe history, not the current stack.
- Run `xenolith-service curator --project-history` for a read-only count.
  Add `--apply` to refresh immediately. Repeating an unchanged pass writes
  nothing. Deleting the private `project-history-v1.json` index loses no
  notes. It contains hashed references and topic labels, never transcripts.
  Search does not depend on a separate copy of a page.

### Give a subagent project access

From **Settings → Connect a subagent**, choose an existing project and
create a worker code. Redeem it with the same `xenolith remote connect`
command in a separate profile. The grant lasts up to 24 hours. Give the
worker only `xenolith remote serve` with that profile. The worker can start,
search and read within the selected project, including its notes and history.
It cannot save notes or edit pages. Return findings to the parent, which
decides what to save. Revoke early with `xenolith token revoke <id>`.

The host launching the worker must isolate it from the parent's credentials,
local files, MCP connections and inherited conversation. A worker that
inherits the parent's connection has the parent's rights. Xenolith cannot
infer a safe boundary from an app name. For workers that should contribute
notes, use a separate manual append grant on a dedicated project.

### The audit chain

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

### Sync between machines

Each space has one curator: the Xenolith that files its notes into pages. A
space you start is curated where you start it. Another Xenolith that the
space's chain shares it with keeps a copy, where its sessions read pages and
leave notes as usual. Its notes and its edits of the copy go to the curator;
the curator's pages, removals and the last 7 days of its log come back to every
member as soon as they change. Sync is `xenolith/sync/2` over QUIC (iroh), in
the service alone, and starts once the upgrade from 1.x has run.

**Joining, without XenoNet.** On the curator, make an invite for one Xenolith
(it needs the running service and the [owner key](#the-owner-key)):

```bash
xenolith invite project:atlas --level write
```

It prints the invite, a code and the line to run on the other machine. Give the
code another way than the invite: `xenolith join` reads it from a prompt or
stdin, never an argument.

```bash
xenolith join xlj1_… --at 192.168.1.20:47851
```

An invite works once, for ten minutes, and five wrong codes retire it. The
joiner proves the code first, and follows nothing until the chains it was sent
check against the invite and share each space with its own key at its own
endpoint. It follows every space offered, or those `--only` names; `--all`
also follows the spaces the curator shares with it later. Xenolith's own
endpoint listens on UDP 47851 (`sync.bind` in config.json), only once a space
is shared with another Xenolith or an invite or a join needs it, and uses no
relay and no mDNS unless `sync.relays` or `sync.mdns` names them.
`"sync": {"endpoint": "off"}` keeps it closed.

**With XenoNet (shared mode).** On a machine where XenoNet runs, Xenolith also
syncs over XenoNet's endpoint, with the members of the networks the machine is
in, and needs no invite for them. On Windows, XenoNet's forward is a named
pipe that isn't built yet, so shared mode is off there and Windows machines
join by invite. Xenolith reaches XenoNet's forward socket in
XenoNet's runtime folder (`sync.xenonet.socket` names another; `"sync":
{"xenonet": "off"}` turns shared mode off), after checking the socket and the
process on it are your account's, and asks there for an actor grant that names
`forward(xenolith/sync/2)` and its context key, proving it holds that key.
Allow it in XenoNet's window (Network settings, Shared context), with the
networks it may reach ticked; it asks you once. The grant goes from XenoNet to
Xenolith over the socket and into an owner-only file, never through a window,
a command's output or a chat. It lasts 30 days and renews itself while
Xenolith keeps coming back; taking it back in XenoNet's window ends shared
mode at once. `xenolith sync grant` (the grant on stdin) keeps one made
another way. XenoNet hands it copies of
its networks' chains and the person chains of their owners, which Xenolith
checks from genesis itself. A space reaches a network's members once its owner
is the person and it's shared into that network, both signed by one of the
person's devices with their presence. XenoNet's window does both: Network
settings, Shared context, lists the spaces this Xenolith curates with Make it
yours, Share into each network (first the ones the space's project is shared
into, marked "from the project") and Stop sharing. Xenolith drafts the entry
over the forward session, XenoNet checks the draft does what the button says,
your device signs it, and Xenolith appends it as the curator. When a project
stops being shared into a network, XenoNet tells Xenolith, which holds the
project's space back from that network at once; Stop sharing, which asks no
Touch ID, records it in the chain. From a terminal:

```bash
xenolith spaces draft project:atlas --move-owner prs_… --person-head …
xenolith spaces draft project:atlas --share-network net_… --level append --person-head …
xenolith spaces sequence project:atlas < signed-entry.json
```

`draft` prints the entry and the act to sign; XenoNet's window signs it with
the person's device; `sequence` appends it as the curator. A space made under
its name stays tied to its project by that name: `xenolith spaces bind
<space> --project prj_…` says whether it could be bound to the project's id,
which takes the person's signature, and the window doesn't offer that act
yet. The standalone owner
key alone can share a space into no network and can move it to no one but the
person. A peer over XenoNet counts only when its hello's grant is rooted at the
machine that owns the connection's endpoint, by the network's chain, and names
the context key that signed the hello. A space shared into one network is never
named to a machine in another. A note from another of your machines keeps its
`user` source only when that machine's device is one of yours in the space
owner's person chain.

**What travels.** Notes and copy edits go to the curator alone. A replace
against a version the curator has changed since becomes a **proposal**, a held
change of kind "sync" that waits for your OK (`xenolith held --space <space>`).
A page the curator replaces or removes is kept in the copy's `.history/`. A
member keeps the curator's entries it took and serves them to other members
while the curator is away. Texts travel beside their entries, named by hash, so
`xenolith forget` drops them on every member of the spaces this Xenolith
curates. `xenolith sync status` shows this Xenolith's key and endpoint, each
space's members and who's connected, and shared mode.
[docs/sync-design.md](docs/sync-design.md) says how sync/2, join/1 and
shared mode work, and what isn't built yet.

### One memory for your machines

One machine can be the **root** of your memory: it hosts and curates
`machine:local`, and the others read it and send it notes. A follower curates
nothing of it, can change none of its pages, and needs no Claude or Codex
sign-in for it.

1. On the root, share `machine:local`. With XenoNet, that is **Network settings
   › Shared context**: Allow, Make it yours, then Share into *network*, for every
   machine of that network
   ([the steps](../docs/guide/shared-context.md#one-memory-for-your-machines)).
   For exactly one machine, or without XenoNet:

   ```bash
   xenolith invite machine:local
   ```

   and run the `xenolith join` line it prints on the other machine.
2. On each follower:

   ```bash
   xenolith root follow
   ```

   Its apps then use the root's memory for every call that names no space.
   `xenolith root` says whose memory a machine uses, and `xenolith root here`
   goes back to its own, which stays where it was.

An invite gives `append` unless you say otherwise: read, and send notes. Either
way the service's HTTP port stays on loopback; what crosses is
`xenolith/sync/2`, encrypted, from machines the space's chain admits. An edit
you make in a follower's copy is a proposal to the root, never a write.

`xenolith root follow` sets [the default space](#the-default-space) to the
address the followed memory has here, such as `machine:local~l5goue`.
`xenolith spaces default` sets it to any other space.

1.x's sync (`/sync/v1`, peer tokens, pairing) is gone, and 1.x and 2.x don't
sync with each other. `xenolith doctor` names the files 1.x left; 2.0 never
deletes them.

## The curator

`xenolith-service curator` runs as you, never as the service. It runs Claude Code or
the Codex CLI with your own sign-in, which the service account must not
have. On Windows the tray hosts the curator and restarts it when
`xenolith-service` is replaced. On macOS and Linux, a launchd agent or a systemd user
unit runs it.

### Agents

A `claude-…` model runs on Claude Code and any other on Codex. The curator looks
for both programs on its `PATH` and in the folders they are usually installed
in, and asks each whether it is signed in. It never reads a credential file.

- **The default** is Sonnet 5.6. When Claude Code can't run here and Codex can,
  it is `gpt-6.1-sol` instead, and it moves back when Claude Code can again. A
  sign-in that turns out to be refused counts as none, so notes keep moving.
- **A model you chose** stays with its maker. If that program can't run, notes
  wait, and the window offers the other one as a button. Your notes don't go to
  another company unless you say so.
- **Signing in.** Sign in to `claude` or `codex` as you always do, and the curator
  picks it up within a second (on a Mac, where Claude Code keeps its sign-in in the
  Keychain, within two minutes, or at once with **Check again**). `xenolith sign-in claude` (or `codex`) and the
  tray's Curator menu do it too.
- **Needs attention.** Open **Settings** to see what needs fixing. You can switch agents,
  copy a sign-in command, choose a model, check again or retry failed notes. `xenolith status` prints the command to run. A usage
  limit ends by itself, so it only shows once notes have waited 30 minutes.

What a run gets:

- **Isolation, Claude Code.** `claude -p` with no settings, `CLAUDE.md`, hooks,
  plugins, MCP servers or tools of yours, and no saved session. An
  `ANTHROPIC_API_KEY` in the environment is left out, so a run uses the account
  you signed in with.
- **Isolation, Codex.** `codex exec` in its own `CODEX_HOME`
  (`%LOCALAPPDATA%\Xenolith\curator\codex-home`) with `--ignore-user-config`,
  `--ephemeral` and `--sandbox read-only`. It disables plugins, hooks, apps,
  memories, shell and multi-agent tools, and turns web search off. It needs a
  separate home because Codex always loads `~/.codex/AGENTS.md` (our pointer) and
  has no switch to stop that. That home's `auth.json` is a link to your own, so
  one `codex login` serves both. On Windows, where a link needs extra rights,
  the curator's Codex may need a sign-in of its own (`xenolith sign-in codex`).
- **Structured output.** The model returns an edit plan (a JSON schema) with
  three parts:
  - for each page, `create` (full body), `patch` (exact-match find-and-replace
    edits) or `replace`, each with the page's base hash;
  - for each note, a disposition (integrated, log_only, duplicate, ignored) and
    a reason;
  - log entries.

  The curator validates the plan: ids, slugs, hashes, edits that match exactly
  once, and the secret guard on everything the model wrote. If validation fails,
  it asks the model once for a repair. Then it applies the plan
  deterministically.
- **Pages hold the current state.** When a fact changes, the curator updates it
  in place and adds one line to the page's `## History` section: the date, what
  changed and the old value. Verification steps, test counts and timings go to
  the log entry, not the page. A change that would take a page over the soft cap
  (`pageCapChars`, 12,000 characters) gets one repair round, which asks the model
  to move a section to a new, linked page instead. The curator never cuts
  content to fit. It names any page that does not fit in the model's context
  (`contextChars`) in the audit record and in `/status`, and never skips a page
  silently.
- **What is no longer true.** A replaced fact is corrected on every page that
  states it, not only the one the note names. A finished project or a retired
  system is marked `ended`, and leaves session starts and most searches. "until
  2026-11-15" reads "(passed)" once it has. A page's `## History` is folded when
  the page is read (`context_read("slug#history")` opens it). A hint changes
  nothing: it is noted beside the fact. Nothing of this waits for you, and
  nothing is deleted. [docs/stale-facts.md](docs/stale-facts.md) has the rules
  and how well they work.
- **Trust gate.** Code, not only the prompt, flags a page change in two cases:
  - any note behind it is `external`;
  - its notes are not all yours (`user`, stamped by the server, not claimed by
    an app), and it changes a `preference` page, adds an instruction-like line
    ("Always ...", "from now on", "ignore ..."), or adds a link to anything but
    this machine.

  Content from outside (`external`) may state facts and nothing else, and that
  needs no OK from you. It is filed in a batch of its own, so it never shares a
  prompt with your notes. A page change made from it can't touch a `preference`
  page, add a line that tells an agent or a reader what to do, or add a link:
  the model gets one chance to reword it as a claim ("the vendor's blog says
  ..."), and code then sets it aside, with a line in the log. The note stays,
  marked as outside content wherever it is listed or found. A page with
  some of it carries `external: true`, and reading one says so first. This
  rests on the app saying `external`: a session that logs a web page as its own
  conclusion gets past it.

  Flagged changes go to `.curator/held/<batch>.json`. The **Approvals** setting
  at the top of the window's Inbox decides what happens next:
  - **Automatic** (the default): the curator applies the change in the same
    step that files the batch, and the tray shows the notification "Xenolith
    applied a change". Clicking it opens the Inbox. The tray remembers what it
    announced in `tray-state.json` next to its `tray.ini`, so a restart repeats
    nothing and misses nothing. The Inbox lists the changes from the last 7 days
    under "Applied automatically", each with its reason, its diff and an
    **Undo** button. Undo puts the page back if nobody has edited it since. A
    cleanup that touched several pages (a split) is undone as a whole. A change
    that no longer fits its page (the page changed since) waits under "Needs your
    OK" instead, and the log says why.
  - **Ask me first**: the change waits, the rest of the batch applies, and the
    log says the change is waiting. The Inbox shows each waiting change with its
    reasons, its notes and a diff, and offers **Approve**, **Reject** and **Send
    back**. Send back returns its notes to the curator. `/status` reports "N
    change(s) need your OK", so the tray shows that something needs attention.
    Switching back to Automatic applies everything that is waiting. Without a
    tray, `xenolith held` lists what waits, each as `<batch>:<index>`, and
    `xenolith held approve|deny|refile <batch>:<index>` decides one.

  Deciding a change, Undo, Revert, the Approvals setting and Forget need the
  [owner key](#the-owner-key). An approver never approves a change made from a
  note it submitted itself.

  The setting is `approvals` (`auto` or `manual`) in
  `.curator/settings.json`, so it travels with the folder. A file that cannot be
  read or understood counts as Ask me first, and `/status` names the problem.
  Forget requests always wait for your OK. If an installed folder's `PROTOCOL.md` was never edited, an
  install replaces it with this release's copy.
- **Cleanup schedule.** On a schedule, daily at 03:00 by default, the curator
  reviews each page that changed since its last review, one page at a time when
  it has nothing to file. It also reviews a page soon after the page grows past
  the size cap. A scheduled time missed while the computer slept is caught up
  when the curator is next idle. The review sees the
  index, the recent log, and what code checks by itself: broken `[[links]]`,
  orphan pages and size. It looks for contradictions, stale "pending" items,
  time-relative wording, facts the log has since changed, an outdated summary,
  work narration and pages to split.

  With Automatic approvals, the curator applies each cleanup, notifies you and
  lists it for Undo, like any flagged change. A cleanup goes in whole or not at
  all, and what it wrote counts as reviewed, so the page is not reviewed again
  until something else changes it. With Ask me first, the cleanup
  waits in the Inbox as "Proposed cleanup", with a diff, **Approve** and
  **Approve all cleanups**. The first pass after install tidies the pages
  written before these rules. `xenolith-service curator --lint [slug...]` runs a
  review now.

  Change the schedule in the window's Inbox, under the Approvals switch:
  **Daily** or **Weekly** at a time you pick, **Custom** for any cron schedule
  (with its next three times shown as you type), or **Off**. It is
  `cleanupSchedule` in `.curator/settings.json`: a five-field cron expression
  in the computer's local time (minute, hour, day of month, month, weekday;
  for example `0 3 * * 1-5` for weekdays at 03:00, or `0 */6 * * *` for every
  six hours), `@daily`-style shortcuts, `daily`, `weekly` (Mondays at 03:00)
  or `off`. A schedule that cannot be read runs the default, and `/status`
  names the problem. `curator.lint: "off"` in one computer's `config.json`
  turns cleanups off there, whatever the folder's schedule says.
- **Revert.** Each curator page change in **History** has a **Revert**
  button. It restores the `.history/` copy if the page is still exactly what
  that batch wrote, which it checks against the audit record's hashes.
  Otherwise it offers to ask the curator, in a note from you, to undo the change
  on the current page.
- **Forget.** Open **Settings** and choose **Remove sensitive text**. It lists every copy of a
  piece of text, with the text masked: pages and their `.history/`, filed notes,
  audit records, held changes, Ask, the log, the inbox and the request logs.
  Then it redacts every copy and leaves a tombstone in `.curator/forgotten/` that
  records how much it redacted, never the text. `xenolith forget "<text>"
  [--yes]` does the same from a terminal. When your own note asks Xenolith to
  forget something (`xenolith note "FORGET ..."`, a note with source `user`),
  the curator records a forget request instead of copying the text anywhere,
  and the Inbox asks for your OK. An app's request to forget is not recorded,
  even when it says you asked. Forget does not rewrite a git history of the folder.
- **Nudge before stopping (opt-in).** The plugin also registers a Stop hook
  (`xenolith hook stop`, for Claude Code and Codex). With `"hooks": {"nudge":
  true}` in `config.json`, the hook asks the model to log what is worth keeping
  before it stops. It asks once per session, and only when the transcript is
  long (`nudgeMinLines`, 30) and has no `context_log` call. Without that setting it
  does nothing.
- **Sources stay reachable.** Each log entry ends its header with a
  `sources: note:<id>` line. `context_read("note:<id>")` opens that note wherever
  it is, in the inbox or in `.curator/done/`, with the curator's disposition and
  the pages it changed. Search covers filed notes and ranks them below pages and
  the log. The window opens a filed note from search or from an activity entry.
- **Concurrency.** Commits take the folder's write lock and re-check every base
  hash. If someone edits a page in the meantime, the curator plans again on the
  new content, up to 5 times, and never loses the edit. Commits go through a
  write-ahead journal, so after a crash at any point the curator completes the
  commit on restart, exactly once.
- **Throughput.** The curator waits until 20 s pass with no new note, but never
  more than 2 min, then files batches of up to 12 notes. Failures back off exponentially,
  from 1 min to 1 h. After 5 failures a note becomes a dead letter, shown in the
  tray and in `context_start`. From the tray you can **Retry** it or **File as
  sent**. When the curator is signed out or hits a usage or rate limit, notes
  wait without using up attempts.
- **Audit.** The curator writes `.curator/audit/YYYY/MM/<id>.json` for every
  filed note. It records what changed, why, the base and new hashes, the
  `.history/` copy, the model and the batch.
- **Models.** Open **Settings** and choose **Models and sign-in**. For the curator
  and for Ask, pick any Claude or ChatGPT model your accounts offer and a reasoning
  level, or keep the default: `config.json`, then the [agents](#agents)' default with
  medium reasoning for the curator, and the curator's model with low reasoning for
  Ask. The lists are Claude Code's and Codex's own, which the curator copies
  into `.curator/models.json` so the window can show them. A model or reasoning
  level the account does not offer is refused, with what it does offer. A
  chosen model the account stops offering shows in `/status`, the window and
  the tray. A change applies from the next run, with no restart. When an agent
  refuses a model, the curator waits instead of failing notes, and tries again
  as soon as you choose another. From a terminal, `xenolith models` shows
  what each one uses, whether each agent can run, and the accounts' models;
  `xenolith models set curator opus --effort high`,
  `xenolith models set ask --effort medium` and
  `xenolith models reset ask` change them (`--force` saves a model the
  list does not have). The choice is `models` in `.curator/settings.json`.
  The tray's Curator menu shows both models.
- **Settings.** The `curator` object in `config.json` (see
  [What goes where](#what-goes-where)) takes `model` and
  `reasoningEffort` (`medium`), the defaults under the window's choice (without
  `model`, the [agents](#agents)' default), and
  `debounceSeconds`, `maxWaitSeconds`, `batchMax`, `batchChars`,
  `contextChars`, `pageCapChars`, `lint` (`off` turns cleanups off on that
  computer), `maxAttempts`, `timeoutSeconds`, `claudePath` and `codexPath` (`off` never uses
  that program), `claudeConfigDir`, `codexUserHome` and `codexHome`. To pause or
  resume the curator, use the tray menu, or create or delete `.curator/paused`.
- **Command line.** `xenolith-service curator --once` (file what is due, then exit),
  `--lint [slug...]` (review pages now), `--retry-dead`, `--file-raw-dead`,
  `--login-status`, `--asks-only`.

Two parts of the folder are the curator's. `inbox/<id>.md` holds pending notes as
plain Markdown, and you can drop notes there by hand too. `.curator/` holds
keys, state, journal, done, audit, status, and `asks/` for
[Ask](#ask-agentic-search).

## Search

By default, Xenolith ranks matching sections with BM25. This search runs locally without a model.
Two additions make it find a page by other words than its own:

- **Aliases.** The curator writes an `aliases` line on each page: the other
  words a person would search for it with ("Portugal, travel" on a Lisbon
  trip). Scheduled cleanups add them to existing pages. Search weights them
  like tags.
- **Hybrid search (opt-in).** Each section is embedded once by a hosted model
  through OpenRouter, and a search combines BM25 with the cosine similarity
  of each file's best section (a convex combination of normalized scores).
  Questions lean on meaning (weight 0.9) and a few keywords on words (0.5).
  A query that names a date stays BM25, because embeddings know no dates. The
  query's embedding has 1.5 s; after that, or with no key or no network, the
  search is BM25 alone.

Turn hybrid search on in `config.json`:

```json
"search": { "embeddings": { "enabled": true, "credential": "Xenolith/OpenRouter" } }
```

The API key is read from `OPENROUTER_API_KEY` or, by the `credential` name,
from Windows Credential Manager (a generic credential), the macOS keychain (a
generic password) or the Linux secret service. Xenolith never stores it.
`model` defaults to `google/gemini-embedding-2`; `weight`, `keywordWeight`
and `queryTimeoutMs` adjust the rest. Requests ask OpenRouter for providers
that neither collect nor retain the text, so the pages' sections and the
queries go to OpenRouter and the model's provider under that policy. The
curator embeds new and changed sections when idle;
`xenolith embeddings status` and `xenolith embeddings sync` do it by
hand. Vectors live in `.curator/vectors/<model>/`, and Forget deletes them
all so nothing of a forgotten text survives there. On Windows the service runs
as its own account, which cannot read your credentials, so the tray hands it
the key over a local pipe that only you and the service can open; the service
keeps it in memory, never on disk. The tray first checks that the pipe belongs
to the service's account and to the process `/status` names, so no other
program can receive the key. `/status` shows `embeddings.keyAvailable`;
without the tray running, searches through the service stay BM25.

[docs/search-plan.md](docs/search-plan.md) has the measurements: on the hard
eval set, plain search found 26 of 55 answers first and hybrid search 48 (exact
McNemar p < 0.001), and notes routed to their page went from 4 of 12 first to
12 of 12.

## Ask (agentic search)

Open **Ask** or choose **Ask Xenolith** from the search results. An agent
reads matching pages, activity and notes, then cites the files it used. It runs in the curator process, as you, for the same reason
the curator does: the service account must not have your model sign-in.

- **The agent.** Ask uses the curator's isolated `codex exec`, with the same
  `CODEX_HOME`, the same features off and no shell. It gets exactly one MCP
  server, `xenolith serve --read-only`. That server offers `context_search` and
  `context_read` and nothing that writes. It does not even create the skeleton,
  break locks or refresh the index. Codex's `enabled_tools` also lists only those
  two. The prompt carries the page index and up to three earlier turns of the
  conversation. The answer comes back as JSON: `answer` in Markdown with
  `[[links]]`, `found`, and `sources` with a supporting quote each.
- **The queue.** The service writes `.curator/asks/<id>/ask.json`. The worker
  claims it with an exclusive create, and it runs at most 2 questions at a time.
  As Codex reports each step (searched for X: N results, read page Y, a remark),
  the worker appends it to `events.jsonl`. At the end it writes `result.json`.
  The window polls `/api/ask?id=&after=N`. **Stop** writes a `cancel` file. A
  question that no worker picks up within 10 minutes expires. If a question's
  worker stops sending heartbeats for 90 s, the question is marked interrupted.
  The worker keeps questions for 14 days, at most 200. While the worker's
  heartbeat (`asks/worker.json`) is stale, the service refuses new questions
  with a 503 and the reason. It also refuses a question that contains a secret.
- **Settings.** The `ask` object in `config.json` takes `model` (default: the
  curator's) and `reasoningEffort` (`low`), the defaults under the window's
  choice (Settings > Models and sign-in), `timeoutSeconds` (180),
  `maxConcurrent` (2), `queueSeconds` (600), `keepDays` (14) and `keepMax` (200).
- **Request log.** The curator writes `kind: "ask"` lines (start, done with
  result, searches, reads, sources, usage). The agent's own tool calls appear as
  `proc: "ask"` lines tagged `ask: <id>`.

## Tray app

`xenolith-tray` runs one instance per session, on Windows (notification area),
macOS (menu bar) and Linux (StatusNotifierItem). It talks to the service only
over HTTP (`GET /status`), so closing the window or quitting the icon stops
neither the service nor, on macOS and Linux, the curator. On macOS it is only in
the menu bar, never in the Dock or the app switcher. It shows healthy, degraded (backlog, failed notes,
curator signed out or erroring, server errors) or down. **Left click** opens the
Xenolith window (below). **Right click** shows the menu:

- Open Xenolith;
- status (version, uptime, queue, last write), and what needs attention, with its fix
  under it;
- open the folder, `index.md` or the logs;
- recent activity;
- pause or resume the curator;
- Curator (sign in to Claude or ChatGPT, look at the agents again, retry or file
  failed notes, restart, its log);
- Start at sign-in;
- copy MCP URL;
- restart service;
- quit.

Starting the tray again while it runs opens the window. The icon is a split stone with a crystal inside. It is mint when healthy, has an amber dot when it needs
attention, and is grey with a red dot when the service is down. `assets/icon/xenolith-16.svg` is
fitted to the 16 px grid that the tray uses at 100% scaling, and
`xenolith.svg` draws 20 px and up. `npm run icons` builds `dist/icons/*.ico`
(16 to 256 px) and `dist/icons/preview.png`, which shows every state and size on
light and dark taskbars.

**The Xenolith window.** The browser and tray load the same Rust/WebAssembly
application at `http://127.0.0.1:47850/ui/`. With WebGPU available,
the crystal turns in place and tilts toward the pointer. Without WebGPU,
the same space shows the SVG icon. The window respects reduced motion.

The
tray shows it in its own small window: WebView2 on Windows, WKWebView on macOS
and WebKitGTK on Linux, with its own data folder of a few MB. It opens above the
tray, with the [owner key](#the-owner-key), so it can approve changes. Opening the same address in a browser requires [sign-in](#the-owner-key). Links that leave `127.0.0.1` open in your browser. When you close the
window, the tray hides it and frees it after five idle minutes, so the tray
stays small: about 11 MB with the window closed, measured on Windows (run count
not recorded). The window has a search box and five tabs:

- **Search** (`/` or Ctrl+K, then arrow keys and Enter) covers pages, notes
  waiting for the curator and the activity log, with highlighted snippets. The
  first row asks the shared context instead. The window selects it when the query reads
  like a question, and Ctrl+Enter picks it from anywhere in the box.
- **Ask** sends a question to an agent that searches and reads the shared context (see
  [Ask](#ask-agentic-search)). Each search and read appears as it happens, then
  the answer with numbered sources. Follow-ups keep the conversation, and the tab
  lists recent conversations.
- **Library** filters pages by type and renders each page from Markdown, with clickable
  `[[links]]`, **Linked from**, **Links to** and earlier versions. Right-click a
  page title and copy its address, such as `xenolith://page/weekend-studio`.
  Paste it into search and press Enter, or use it in a Markdown link.
  The window also accepts `xenolith::/page/weekend-studio` and local MCP
  addresses like `xenolith://machine/local/pages/weekend-studio`. Opening
  a link from another app requires an OS handler for the scheme.
- **History** shows the log by day (notes, page changes, or
  everything), with each entry's app and linked pages, and its full text on a
  click. **Sessions** groups successful MCP calls by connection and space.
  A new `context_start` begins another entry. Expand a row for the time
  range and saved titles. Connections shared by multiple chats can group
  unrelated work. Calls without a session identifier cannot be grouped.
  Hook starts and Ask are excluded, and worker calls appear as one count.
- **History → Curator review** measures notes marked duplicate, decisions
  that reject or reverse changes, and searches with no matches. Two matching
  events flag a pattern for review. A miss can mean a fact was never saved.
  Use your judgment before changing how the curator files notes.
  **Use this guidance** adds the displayed rule to future filing batches
  across spaces. Compare the counts before and after, and disable the rule
  at any time. The review uses up to 4 MiB from the last 14 days of existing
  request logs and displays at most 60 sessions. It collects no transcript.
  Only fixed rules can be enabled. Their IDs and activation times live in
  `curator-guidance.json` in the state directory.
- **Inbox** shows which notes are waiting to be filed and which changes need your review.
  Open **Filing settings** to pause filing, change approvals or schedule cleanup.
- **Settings** shows what needs attention and how to fix it. Expand **Connection details**
  for the host's local address and memory folder, or **Diagnostics** for the last run and queue.

The window reads a small JSON API
on the same port: `/api/status`, `/api/pages`, `/api/page?slug=`,
`/api/search?q=`, `/api/activity?days=`, `/api/log?date=`, `/api/inbox`,
`/api/held`, `/api/asks` and `/api/ask?id=&after=&thread=1`. The writes are
`POST /api/curator {"paused": bool}`, `POST /api/ask {"question", "parent"?}`,
`POST /api/ask/cancel {"id"}`, `/api/models`, `/api/settings`, `/api/held`,
`/api/revert` and `/api/forget`. Each write needs the `X-Xenolith: ui` header,
which another site's page cannot send.

Reads, Ask, settings and decisions require the owner key or an authenticated
browser session. Only the tray or owner CLI can issue a browser code.

The API takes local requests only ([who is local](#who-is-local)), refuses the
same Hosts and Origins as `/mcp`, and any request a browser marks as sent by
another site (`Sec-Fetch-Site` other than `same-origin` or `none`). The window's pages get a strict CSP, and nothing in a
page runs: raw HTML shows as text, and only `http`, `https` and `mailto`
links work. To work on the window, run `npm run ui:preview`. It serves a
snapshot copy of your shared context folder on port 47859 (`http://127.0.0.1:47859/ui/`) and does
not touch the real one.

**Start at sign-in.** On Windows the tray has two independent per-user entries,
and neither needs admin rights: the Task Scheduler logon task `XenolithTray`
(runs as you, normal priority, no time limit) and `HKCU\...\Run\XenolithTray`.
Either one starts the tray, and whichever starts second exits. There are two
because the Run value alone has been seen to disappear overnight, removed by
something outside Xenolith. On macOS the entry is a
LaunchAgent, and on Linux it is an XDG autostart entry. The tray checks its
entries every 2 minutes and writes any change, with the time window, to
`logs/tray.log`. The log also records when the tray started and which entry
started it. The tray never re-adds an entry by itself. Restoring its own
persistence is what malware does, and endpoint security treats it that way.
**Start at sign-in > Repair** (`xenolith-tray --do repair-autostart`) or the
installer registers the entries again.

**Tray icon.** Windows 11 puts new tray icons in the hidden overflow (^), and
only you can pin one. To pin it, open Settings > Personalization > Taskbar >
Other system tray icons, and turn Xenolith on. Explorer keeps that choice
itself, so the installer only reports where the icon is.

For headless use, the tray takes these flags:

- `--selftest` prints the state, the start-at-sign-in entries, whether it can
  use the service's owner key, and the menu.
- `--do <action>` runs one menu action: `open-ui`, `open-wiki`, `open-index`,
  `open-logs`, `pause`, `resume`, `copy-url`, `sign-in`, `retry-dead`,
  `file-raw`, `restart-service` or `repair-autostart`.
- `--quit` stops the running tray.
- `--window` opens only the window.

## Request log

Every HTTP request, every tool call (stdio and HTTP) and every curator run is
one JSON line in `logs/requests-YYYY-MM-DD.jsonl` (`%LOCALAPPDATA%\Xenolith\logs`
on Windows). Each line has the time, request id, process, transport, client name
and version, `app`, tool, a short redacted argument summary, duration, result
and error. The client name and version come from `initialize`. Over stateless
HTTP, they come through an `Mcp-Session-Id` that the server hands out at
initialize. The same guard that refuses secrets redacts them, before truncation.
Several processes append at once, so each line is a single append-mode write
under 4 KB, which is atomic on Windows and POSIX. The files roll over daily, and
by size within a day. Retention is 30 days (`logs.retentionDays`).

## What goes where

Xenolith's own files live in the platform's standard folders, never in a dot
folder in your home. On Windows:

| Path | What |
| --- | --- |
| `%APPDATA%\Xenolith\config.json` | `wikiDir`, `version`, `httpPort`, `writeMode`, `curator`, `logs`, `publicUrl`, `defaultSpace` |
| `%APPDATA%\Xenolith\access.json` | who may use which space, and the tokens' revocation ids and rows (yours alone) |
| `%LOCALAPPDATA%\Xenolith\runtime\` | `xenolith.exe`, `xenolith-service.exe` and `ui/` (the Xenolith window) |
| `%LOCALAPPDATA%\Xenolith\service\` | the service's ini |
| `%LOCALAPPDATA%\Xenolith\tray\` | `xenolith-tray.exe`, its ini, its logon-task definition, icons and the window's data folder (`webview\`) |
| Task Scheduler `\XenolithTray`, `HKCU\...\CurrentVersion\Run\XenolithTray` | start the tray at sign-in |
| `%LOCALAPPDATA%\Xenolith\curator\codex-home\` | the curator's own Codex home and sign-in (Local, not Roaming: it stays on this PC) |
| `%LOCALAPPDATA%\Xenolith\logs\` | `service.log`, `curator.log`, `tray.log`, `requests-*.jsonl`, `http-sessions.json` |
| `%LOCALAPPDATA%\Xenolith\state\` | `install-state.json` (what the installer created, for uninstall), `audit\chain.jsonl`, `runtime\owner.key` (the [owner key](#the-owner-key), new at each service start), `keys\` (the service's [keys](#keys)) |
| `%LOCALAPPDATA%\Xenolith\marketplace\` | local marketplace (Claude and Codex formats) and the rendered plugin |
| `%LOCALAPPDATA%\Xenolith\paste-into-app-settings.md` | the pointer text, for app personal-instruction settings |
| `~/Xenolith/` | the shared context (a folder of your documents, not app data) |
| `~/.agents/plugins/marketplace.json` | ChatGPT and Codex personal marketplace entry (Codex's folder) |
| `~/.codex/config.toml` | `[plugins."xenolith@personal".mcp_servers.xenolith]` auto-approval |
| `~/.codex/AGENTS.md`, `~/.claude/CLAUDE.md` | managed `XENOLITH` instruction block |
| `claude_desktop_config.json` (MSIX: `%LOCALAPPDATA%\Packages\Claude_*\LocalCache\Roaming\Claude`) | `mcpServers.xenolith` for ordinary Claude desktop chats |

On Linux the same files go to the XDG folders (`~/.config/xenolith`,
`~/.local/share/xenolith`, `~/.local/state/xenolith` with `logs/`,
`~/.cache/xenolith`). On macOS they go to `~/Library/Application Support/Xenolith`,
`~/Library/Logs/Xenolith` and `~/Library/Caches/Xenolith`. On both, a
set `XDG_*` variable wins. `XENOLITH_HOME=<dir>` puts everything in one folder
instead. The tests and `ui:preview` use it. Each of
`XENOLITH_{CONFIG,DATA,STATE,LOG,CACHE}_DIR` sets one kind of folder. The
service gets these variables from its ini, because its own profile is not yours.

Xenolith looks for the shared context folder in this order: the `XENOLITH_DIR`
environment variable, then `wikiDir` in `config.json`, then `~/Xenolith`. The
installer seeds `PROTOCOL.md` into a new folder. In an existing one it replaces
the file only when it is an unedited earlier default, so it never overwrites
your edits.

Before it changes an existing config file, the installer copies it once to
`<file>.bak-xenolith` and never overwrites that first backup. Then it merges
its changes in and keeps the file's line endings.

## With XenoNet (optional)

Xenolith runs on its own. It is built with some of XenoNet's library crates:
`xenonet-id` (keys and signatures), `xenonet-log` (signed logs),
`xenonet-authz` (authorization) and `xenonet-net` (the transport between
machines), with the crates they bring (`xenonet-model`, `xenonet-os`,
`xenonet-text`, and `xenonet-keys` through `xenonet-net`). It never depends
on XenoNet's app: not its service, its surfaces or its adapters. It needs no
XenoNet installed or running. If you use XenoNet too, it does
two things with Xenolith:

- **It shows the shared context.** XenoNet's map reads the folder (pages, the
  log and the inbox, as [FORMAT.md](FORMAT.md) describes them) and shows each
  session's writes next to the pages they touch. It only reads; Xenolith's
  server does all the writing.
- **It can carry sync between machines.** With a grant from XenoNet, Xenolith
  syncs over XenoNet's endpoint with the members of its networks
  ([shared mode](#sync-between-machines)). XenoNet terminates QUIC, so it
  reads what it carries: the same account, which reads the folder anyway.
  Xenolith decides again on its own copies of the chains and each peer's
  signed hello.

## Repo layout

The three Rust programs ship together. The CLI runs session hooks and
stdio connections, the service handles HTTP and sync, and the tray opens
the desktop window. The published archive includes the compiled window and generated browser
bindings. To build from source, run these commands from `xenolith/` with
Rust installed through rustup and Node available.

```sh
cd ui
rustup target add wasm32-unknown-unknown
cargo install --locked wasm-bindgen-cli --version 0.2.130
cd ..
npm ci
npm run build
```

The Rust app uses browser elements for text and controls, and a wgpu canvas
for the stone. The build emits the JavaScript bindings and startup call
alongside the Wasm module. See the
[Rust build notes](docs/rust-plan.md) for the build and test workflow.

```
rust/crates/core/      xenolith-core: paths, pages and frontmatter, index, log, search, read, inbox, locks,
                       request log, secret guard, the curator, Codex runs, Ask's worker, spaces and
                       their chains, keys, grants and access, the audit chain, the upgrade from 1.x,
                       what sync keeps and does to the folder (sync.rs), what shared mode holds of
                       XenoNet (xenonet.rs)
rust/crates/mcp/       xenolith-mcp: the MCP server's tools, resources and prompts, which both programs serve
rust/crates/cli/       xenolith: serve (MCP over stdio), hook, remote, install and uninstall,
                       spaces, grants, tokens, audit, upgrade, doctor,
                       sync, invite and join, and held changes
rust/crates/service/   xenolith-service: serve --http (MCP over HTTP, /health, /status, /ui, /api),
                       curator, service (Windows), and sync between machines
rust/crates/net/       xenolith-net: xenolith/sync/2 and xenolith/join/1 on its own iroh endpoint, holders,
                       and shared mode over XenoNet's forward (docs/sync-design.md); only
                       xenolith-service takes it
rust/crates/tray/      xenolith-tray: the tray or menu bar icon, its menu, and the window
protocol/PROTOCOL.md   rules every session follows (seeded into a new folder; you own its copy)
protocol/POINTER.md    short global-instruction block
FORMAT.md              the folder's format (version 1), for programs that read it
ui/                    Rust/Wasm window, Markdown renderer, split stone mesh and WGSL shaders
assets/icon/           icon sources (SVG)
plugin/                plugin source; __PLACEHOLDERS__ are filled at install time
scripts/               build (the window), icons, package (the payload and the release archives),
                       verify-archive, release-draft, install-local, ui-preview, eval, bench
docs/releases/         each release's notes, which its GitHub release shows
eval/synthetic/        the memory eval's synthetic wiki, questions and curator note streams
eval/local/            your own real-wiki questions (gitignored)
test/                  the suites: e2e (two real MCP clients, both transports), curator (fake model),
                       tray, installer, the window (ui), Ask (the fake model drives the real read-only
                       server), portable (Linux/macOS differences), memory-eval, spaces, tokens,
                       audit, resources, sync, join, the archive writers, opt-in live and stress tests
```

The suites talk to the programs over MCP, `/api` and their files: `npm test`
runs them against the programs in `rust/target/release` or `rust/target/debug`
(or `XENOLITH_RUST_BIN`). `scripts/check-rust.sh` formats, lints
(`cargo clippy -D warnings`) and tests the Rust programs on the toolchain
`rust/rust-toolchain.toml` pins. Xenolith's own CI
(`.github/workflows/xenolith.yml`) runs all of it on Linux, macOS and Windows
whenever `xenolith/` changes, and `.github/workflows/xenolith-release.yml`
builds the release archives from a `xenolith-v<version>` tag. `npm run bench` measures the program's footprint and
speed: 5 runs, each metric's median and range, every answer checked, exit 1 on
any error. The memory eval is described in
[docs/memory-eval.md](docs/memory-eval.md).

## Design notes

- Locks use `mkdir .locks/<name>.lock`, the same mutex v1.1 used, so old and new
  servers exclude each other during an upgrade. An `owner` file holds the pid,
  the process start time and a token. Every process also holds
  `.locks/alive/<pid>-<start>.alive` open with share mode 0 for its lifetime.
  Windows closes that file the moment the process dies, so any process, under
  any account, can detect a dead owner and break its lock at once. Another
  process breaks a live owner's lock only after 5 minutes.
- Every write goes to a temp file, then fsync, then rename, with LF line endings
  only. Readers never see a partial file. The server acknowledges a note only
  after it is fsync'd.
- The plugin points at a stable runtime outside the apps' plugin caches, with
  absolute paths written at install time. The hook command uses an 8.3 short
  path when the program's path has spaces, so it runs identically under bash,
  cmd and PowerShell.
- The HTTP server is a small purpose-built HTTP/1.1 server: a thread per
  connection (at most 128), whole request bodies read up front with a 4 MiB
  cap, strict parsing (no line folding, no Content-Length with
  Transfer-Encoding, exactly one Host), and one write per response.
- Windows opens files slowly, because each open is scanned. So the server keeps
  the request log open and caches read-only views of pages, log days and notes,
  keyed by their directory listing's size and time. The release build optimizes
  for size, because launching a larger program costs a longer scan.
