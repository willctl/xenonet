<img src="assets/icon/xenolith.svg" width="72" height="72" align="right" alt="">

# Xenolith

Xenolith gives Claude Code, Codex and other MCP clients a shared Markdown library.
Save a decision in one app and pick up the reasoning in another.
You can read and edit the files in any text editor.

[Watch a 32-second handoff](docs/showcase/xenolith-demo.mp4) · [Install](#install) · [Connect another device](#connect-another-device) · [Security](SECURITY.md)

<a id="install-upgrade-uninstall"></a>

## Install

Install Xenolith where you want to keep the files. It runs independently of XenoNet.
If you already run Xenolith elsewhere, [connect to it](#connect-another-device).

**macOS or Linux**

```sh
curl -fsSL https://raw.githubusercontent.com/willctl/xenonet/main/xenolith/install.sh | sh
```

**Windows** · Run PowerShell outside your chat app.

```powershell
irm https://raw.githubusercontent.com/willctl/xenonet/main/xenolith/install.ps1 | iex
```

The installers download the latest published Xenolith release and verify its
checksum. They configure supported apps to approve Xenolith tools by default.
For manual approval, [install from an archive](docs/install.md#install-from-an-archive) with `--no-approve`.

1. Restart your apps. Approve the hooks if prompted. Run `xenolith doctor` to check the connections.
2. Open Xenolith from the tray or menu bar. Check **Settings** for a signed-in Claude Code or Codex CLI. The curator and **Ask** use that account.

<details>
<summary>What leaves this computer?</summary>

Keyword search runs locally. The curator sends selected notes and pages
to the configured model for filing. For automatic projects, it can also send
[filtered evidence for worker summaries](docs/projects.md#how-workers-learn-from-older-pages). Ask sends the question and the context it reads.
Optional embeddings send text to a separate provider.
Review [data handling](SECURITY.md) before saving sensitive information.

</details>

## Try a handoff

In Claude Code, ask Xenolith to save a decision.

> Save this for the trail guide. We publish on Fridays so the field team can check bridge closures on Thursday.

In Codex, start a new conversation connected to the same library.

> Search Xenolith. Why do we publish the trail guide on Fridays?

The second agent can find the note as soon as you save it. The curator files
it into the library later. Open **Inbox** to review that work or **History**
to see what changed.

<a id="spaces-and-access"></a>
<a id="use-a-remote-xenolith-from-a-hook-or-desktop-app"></a>
<a id="sync-between-machines"></a>

## Connect another device

| I want to… | Start here |
| --- | --- |
| Use one library from another app or hook | [Set up direct HTTPS](docs/clients.md#host-without-a-proxy) or [pair an app](docs/clients.md#pair-an-app) |
| Open the library in a browser | [Pair a browser](docs/access.md#pair-a-browser) |
| Give a worker access to one repository | [Set up project access](docs/projects.md) |
| Keep a local copy on both computers | [Sync selected spaces](docs/sync.md) |

This README describes `main`. Direct HTTPS hosting, pairing codes, automatic project
access and worker summaries came after [2.5.0](docs/releases/2.5.0.md).
For that release, use [manual client setup](docs/clients.md#manual-setup-and-server-configuration).

<details>
<summary>How do I review, update or remove Xenolith?</summary>

<a id="from-1x-to-20"></a>

- [Manage the installation](docs/install.md) or [upgrade a 1.x library](docs/upgrade.md).
- [Find a note](docs/window.md), [review filing decisions](docs/curator.md) or [locate the files on disk](docs/operations.md#what-goes-where).
- [Inspect permissions and revoke access](docs/access.md) or [troubleshoot the service](docs/operations.md).

</details>

[Build and test](docs/development.md) · [MCP tools](docs/tools.md) · [Folder format](FORMAT.md) · [Release notes](docs/releases/) · [License](LICENSE)

Reading this in a release archive? [Open the guides on GitHub](https://github.com/willctl/xenonet/tree/main/xenolith).
