# Service and files

## The service

The installer registers a per-machine service that serves Streamable HTTP on
`http://127.0.0.1:47850/mcp`. Installed apps use authenticated stdio. The service handles
the tray, browser and HTTP clients.

- **Windows:** the service `Xenolith` runs `xenolith-service service`, which hosts the
  HTTP server in that one process. It starts at boot and runs as the virtual
  account `NT SERVICE\Xenolith`. That account's only rights are Modify on the
  shared context folder, the logs and the state folder (the audit chain and the [owner
  key](access.md#the-owner-key)), and Read on `%APPDATA%\Xenolith` and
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
restarts it the same way. The loopback endpoints refuse any Host other than
`127.0.0.1` or `localhost`, and any cross-origin browser request, so web pages
cannot reach them, even through DNS rebinding.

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
| `%APPDATA%\Xenolith\config.json` | `wikiDir`, `version`, `httpPort`, `writeMode`, `curator`, `logs`, `publicUrl`, `https`, `defaultSpace` |
| `%APPDATA%\Xenolith\access.json` | who may use which space, and the tokens' revocation ids and rows (yours alone) |
| `%LOCALAPPDATA%\Xenolith\runtime\` | `xenolith.exe`, `xenolith-service.exe` and `ui/` (the Xenolith window) |
| `%LOCALAPPDATA%\Xenolith\service\` | the service's ini |
| `%LOCALAPPDATA%\Xenolith\tray\` | `xenolith-tray.exe`, its ini, its logon-task definition, icons and the window's data folder (`webview\`) |
| Task Scheduler `\XenolithTray`, `HKCU\...\CurrentVersion\Run\XenolithTray` | start the tray at sign-in |
| `%LOCALAPPDATA%\Xenolith\curator\codex-home\` | the curator's own Codex home and sign-in (Local, not Roaming: it stays on this PC) |
| `%LOCALAPPDATA%\Xenolith\logs\` | `service.log`, `curator.log`, `tray.log`, `requests-*.jsonl`, `http-sessions.json` |
| `%LOCALAPPDATA%\Xenolith\state\` | `install-state.json` (what the installer created, for uninstall), `audit\chain.jsonl`, `runtime\owner.key` (the [owner key](access.md#the-owner-key), new at each service start), `keys\` (the service's [keys](access.md#keys)) |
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
