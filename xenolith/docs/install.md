# Install and maintain Xenolith

[Quick install](../README.md#install) downloads the latest published release.
Choose an archive to inspect the files first or change the installer options.
For a computer that only needs access to an existing server, follow
[Connect a client](clients.md) instead.

## Install from an archive

1. Find the `xenolith-v<version>` tag on the [releases page](https://github.com/willctl/xenonet/releases).
   Choose `darwin-arm64` for Apple silicon, `darwin-x64` for Intel Macs,
   `linux-x64` for Linux or `win32-x64` for Windows.
2. Check the archive against `SHA256SUMS`. The [release notes](releases/)
   include platform requirements and verification commands.
3. Extract it. In the extracted directory, run `./xenolith install` on
   macOS or Linux, or `.\xenolith.exe install` in Windows PowerShell.
   Append `--no-approve` to keep tool approval under your control.

Use a regular terminal on Windows. A terminal inside a packaged app can
redirect files to storage the service cannot see. Windows asks for permission
to register the service on the first install.

## Use the CLI

Open a new terminal after installation. Run `xenolith doctor` to check
the install or `xenolith pair` for a one-time browser code.

- On Windows the installer adds the runtime directory to your user PATH.
  Close the terminal application first so new shells inherit the change.
- On Linux it links `~/.local/bin/xenolith` and adds that directory to
  your login profile if needed. Until the next login you can run
  `~/.local/bin/xenolith pair`. If the link name is taken, use the runtime
  path printed by the installer. Uninstall removes only the managed entries.

## Installer options

| Option | Effect |
| --- | --- |
| `--wiki-dir <path>` | Choose the Markdown folder. |
| `--port N` | Choose the local HTTP port. |
| `--https`, `--listen`, `--cert`, `--key` | [Serve browsers and apps directly over HTTPS](clients.md#host-without-a-proxy). Supply all four together. |
| `--no-https` | Remove the optional HTTPS listener. |
| `--no-approve` | Skip automatic tool approval in the supported apps. Unattended calls can fail without permission. |
| `--approve` | Restore automatic approval after opting out. |

The installer tests the local connections and reports any app it could
not configure. Close Claude Desktop before installing so it can update
the app's configuration. Approve Codex hooks in the app or through `/hooks`.
[Files and service accounts](operations.md) lists what the installer changes.

## Update or repair

| Task | Command |
| --- | --- |
| Check for a newer release | `xenolith update --check` |
| Install it and keep the current settings | `xenolith update` |
| Check app connections | `xenolith doctor` |
| Reconnect apps after a configuration change | `xenolith update --reinstall` |

Restart connected apps to load the updated plugin. Updates keep your tool
approval choice. See [upgrade a 1.x library](upgrade.md) for older installations.

## Uninstall

Run `xenolith uninstall` to remove the tray startup entries, plugins,
managed instructions and app connections. It leaves the library, programs,
configuration and curator sign-in on disk. Review [where files live](operations.md#what-goes-where)
before removing any remaining data.
