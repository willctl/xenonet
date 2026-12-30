# ![XenoNet](docs/xenonet.svg)

XenoNet maps the coding sessions running on your machines. See which agent
needs an answer, compare edits to the same file and send a message to the
session doing the work.

[Download](https://github.com/willctl/xenonet/releases/latest) · [User guide](docs/guide/README.md) · [Commands](docs/guide/cli.md) · [Privacy](docs/guide/privacy.md)

[![XenoNet console with sessions grouped by project. Open the demo video.](docs/showcase-poster.png)](docs/showcase.mp4)

[Video](docs/showcase.mp4) · [Compare edits](docs/collision.png) · [Themes](docs/guide/themes.md)

## Install

| Platform | What to use |
| --- | --- |
| [Windows](docs/guide/install.md#windows) | The Setup bundle includes Desktop, Service and Tools. |
| [macOS](docs/guide/install.md#macos) | Choose the disk image for Apple silicon or Intel. |
| [Linux x64](docs/guide/install.md#linux) | Install Service and Tools, then open the console in a browser. |

## Try it

Open XenoNet with two sessions working in the same repository.
Press `N` to see questions and permission requests, longest wait first.
If a red arc joins two sessions, open the collision alert to
[compare their edits](docs/guide/console.md#compare-edits).

To connect your agents, run this command in a terminal.

```sh
xenonet connect
```

Review the changes for Claude Code, Codex or Grok Build. Restart the sessions
you connected and run `xenonet doctor`. In Codex, check hook trust with
`/hooks`. Try this in either session.

> Who else is working in this repository? Check whether anyone has claimed the file I want to edit.

A file claim warns the other session. It doesn't lock the file.
[How claims and messages work](docs/guide/agents.md) · [Claude Code plugin](docs/guide/agents.md#as-a-claude-code-plugin)

<details>
<summary>My project is missing</summary>

XenoNet starts with `~/Projects`. [Choose another folder](docs/guide/projects.md#changing-the-projects-folder)
if your checkout lives elsewhere. If a second clone appears as a candidate,
confirm it before using it for claims or handoffs.

</details>

<details>
<summary>What can another session see?</summary>

The service reads local session records. Connecting an agent adds tools
and hooks that let it find peers and exchange messages. Review
[what leaves this computer](docs/guide/privacy.md#what-leaves-this-computer)
before [joining machines](docs/guide/network.md) or
[granting an actor access](docs/guide/actors.md).

</details>

## Work across machines

[Join machines](docs/guide/network.md) to coordinate sessions on different
hosts. [Delegate a task](docs/guide/delegation.md) when another session
should take it on. For decisions you want to find after the sessions end,
[connect Xenolith](docs/guide/shared-context.md).

## Development

[Run from source](CONTRIBUTING.md#running-from-source) · [Architecture](docs/design/direction.md) · [Tests and tooling](docs/guide/development.md) · [Report a security issue](SECURITY.md)

The code uses the [MIT license](LICENSE). The images and videos in `docs/`
are © willctl and fall outside that license.
