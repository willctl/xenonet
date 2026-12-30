# Security

## Reporting a problem

Email [will@willctl.com](mailto:will@willctl.com) privately. Keep details
out of public issues and pull requests until the fix ships.

Include your operating system, `xenonet --version` and steps to reproduce.
Describe what a program could read, send or change and whether it needed
to run locally under your account. Remove credentials and personal data
from any example.

Expect a reply within seven days. Say whether you'd like credit in the
release notes and which name or handle to use.

## Supported versions

Only the [latest release](https://github.com/willctl/xenonet/releases/latest)
receives fixes. [Check for updates](docs/guide/install.md#updates) before reporting.

## What's in scope

Report issues in the service, CLI, hooks, plugins, MCP servers, console,
Desktop, tray, installers or update process. Include problems with the HTTP
API, actor gateway, tunnels, machine network and permission checks.

For issues confined to [Xenolith](https://github.com/willctl/xenolith/security)
or [XenoLib](https://github.com/willctl/xenolib/security), contact that project.

### Examples

- A page, repo, transcript, actor or other machine that makes XenoNet run a program, or run script in the console.
- A way to read transcripts, prompts, keys or tokens through the HTTP API, an MCP server, the gateway or a remote actor's endpoint, beyond what [Privacy and security](docs/guide/privacy.md) says each may read.
- A way for one session or actor to act as another, or to allow an actor, connect Claude Code and Codex, or change your settings from under a session, where XenoNet says it refuses that.
- A request accepted from another host, another origin or another web page.
- An update that installs without matching its manifest's hash.

Problems in Claude Code, Codex, Electron, Node or the apps XenoNet observes belong to those projects. Something you can only do as an administrator, or with physical access to the machine, is usually not a XenoNet bug. Write anyway if you're unsure.

## Known limits

These are how XenoNet works today. They're in the docs, not secret, and a report that only restates one won't lead to a fix on its own.

- The Mac app isn't signed or notarized by Apple yet, and the Windows installer isn't code-signed. macOS and SmartScreen warn the first time you open each version. Signing waits on choosing a publisher identity ([Install](docs/guide/install.md), [Releases](docs/guide/releases.md#signing)).
- XenoNet checks that a request in a session's name comes from that session's process, but on Windows and Linux it can't tell who signed a program, so there a program of yours that calls itself `claude` passes for Claude Code. A process it can't see there, such as one in a container that shares this machine's network, is let through with XenoNet's credential as unchecked, and can't start runs, search or read what sessions said. What's yours to do is refused from under an agent on every system. That refusal follows each process's parent, so a program an agent starts some other way, such as through Task Scheduler, launchd or systemd, an existing terminal, a detached process or with a parent it made up, isn't seen as under the agent. On macOS the check can't tell apart threads of one Codex process, and a session no running process has been seen to hold yet goes to whoever names it first ([Privacy and security](docs/guide/privacy.md#telling-sessions-apart)).
- Updates and component archives are checked against the release manifest's hashes over HTTPS, not a publisher signature. Unsigned Mac builds only check for releases and never install one ([Components](docs/guide/components.md#updates)).
- A gateway token lets whoever holds it do what that actor can: see who is at work here, send messages and read the ones sent to it. Keep each token in its own app's settings. Connect… makes a new one, and the old one stops working ([Privacy and security](docs/guide/privacy.md#what-leaves-this-computer)).
- The server listens on 127.0.0.1 only and answers only its own address, so any program running under your account on this machine can reach it. That is by design: the `xenonet` command, the hooks and the MCP servers are such programs.

XenoNet has no telemetry and no analytics. Everything that leaves your machine is listed in [Privacy and security](docs/guide/privacy.md#what-leaves-this-computer). Apart from the update check and the plan-usage request to Anthropic, which you can turn off, each item is something you connected or pressed yourself.
