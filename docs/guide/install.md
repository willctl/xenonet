# Install XenoNet

Choose a [release download](https://github.com/willctl/xenonet/releases/latest)
for your system. The packaged apps run without a separate Node.js installation.

| System | Download |
| --- | --- |
| [Windows](#windows) | `XenoNet-Setup` includes all components. `XenoNet-Desktop-Setup` downloads missing components on first launch. |
| [macOS](#macos) | Choose the `arm64` disk image for Apple silicon or `x64` for Intel. |
| [Linux](#linux) | Download the x64 Tools and Service archives and `SHA256SUMS.txt`. |

## First run

1. Open XenoNet or start the service. Check that [your projects](projects.md) appear.
2. To let sessions coordinate, run `xenonet connect` or choose `Connect your agents to XenoNet` in the palette. Review the changes and restart open sessions.
3. Run `xenonet doctor`. If the service is stopped, run `xenonet service start`.
4. Ask an agent to call `peers`. It should list other recent sessions in the same repository. Use `xenonet messages` in a terminal to read their messages.

[Read the map](console.md) · [Check agent setup](agents.md) · [Troubleshoot](troubleshooting.md)

## Updates

Open **Check for XenoNet updates** in the command palette or **Updates...** in the tray or Mac app menu. XenoNet checks after startup and every six hours. Windows downloads Desktop updates in the background and waits for you to choose **Restart and update**. Restarting Desktop keeps the service, terminals and MCP processes running. You can turn off background checks and check manually instead.

The bundle installs Desktop, Service and Tools on first launch. They update separately after that. If a service update finds running terminals, close them and run the update again. Tools updates apply to new commands and MCP processes. [Components and updates](components.md) covers headless installs and the compatibility checks.

If the service refuses an incompatible store, see [component setup](components.md) before reconnecting agents or pairing machines.

Unsigned Mac builds show that a new release is available and link to its download. Replace XenoNet in Applications to update it. Your settings stay in place.

## Linux

Use the Linux x64 archives from the same release. In a directory with
both archives and the checksum file, run the check below. Confirm that
both archives show `OK` before installing.

```sh
sha256sum --check --ignore-missing SHA256SUMS.txt
```

Extract each archive into a separate directory. Start with Tools, then
repeat this command in the extracted Service directory.

```sh
./bin/xenonet setup
```

Follow the setup instructions to add `~/.local/bin` to your `PATH` if needed.
Run `xenonet service start` and open the [console](http://127.0.0.1:47840)
in a browser on that machine. Linux uses the browser for the console.

Run `xenonet service install` to start at login. For a headless machine
that needs to start the service at boot, see [Linux startup](always-on.md#linux).
Continue with [first run](#first-run). Use `xenonet update` for later updates.

<details>
<summary>Uninstall on Linux</summary>

```sh
xenonet disconnect
xenonet service uninstall
xenonet service stop
xenonet uninstall
```

Delete `~/.local/state/xenonet` only if you also want to erase your data.

</details>

## Windows

Run `XenoNet-Setup-<version>.exe`. By default it installs XenoNet for you only, in `%LOCALAPPDATA%\Programs\XenoNet`, without an admin prompt. It adds a Start menu entry, an optional desktop shortcut, and an entry in Installed apps.

The wizard asks who to install for, where, and whether to add a desktop shortcut and start XenoNet at sign-in. Both are on for a fresh install. If XenoNet is running, Setup closes it first. Reinstalling keeps your shortcut and sign-in choices.

The first time XenoNet opens, it also offers to start its service at sign-in, so sessions keep coordinating while the window is closed. Background service in the palette or the tray changes that later. See [Keeping the service running](always-on.md).

Setup also adds `%LOCALAPPDATA%\XenoNet\bin` to your user Path, so the [xenonet command](cli.md) works in a new terminal once XenoNet has started. Uninstalling with your data removed takes it out again.

To uninstall Desktop, use Installed apps, or `Uninstall XenoNet.exe` in the install folder. It keeps Service, Tools and your data by default, and stops the service starting at sign-in if you'd turned that on. Choosing to remove data also stops the service and removes the installed components.

The Windows installer is unsigned. Check its source and release checksum before continuing if SmartScreen displays a warning.

### Silent install and uninstall

`XenoNet-Setup-<version>.exe /S` installs XenoNet for the current user, with Start menu and desktop shortcuts, starting at sign-in, and with the xenonet command on the user's Path. It doesn't start the app. Add these options after `/S` to change what it does:

| Option | Effect |
| --- | --- |
| `/NODESKTOP` | Skips the desktop shortcut. |
| `/AUTOSTART` | Starts XenoNet at sign-in, hidden in the tray. A fresh install does this unless you add `/NOAUTOSTART`. |
| `/NOAUTOSTART` | Doesn't start XenoNet at sign-in. |
| `--force-run` | Starts XenoNet when Setup finishes. |
| `/allusers` | Installs for all users, in Program Files. Run it elevated. |
| `/D=C:\Apps\XenoNet` | Installs in the folder you name. It must be the last argument. |

To uninstall silently and keep your data, run:

```bat
"%LOCALAPPDATA%\Programs\XenoNet\Uninstall XenoNet.exe" /S
```

Add `/PURGE` after `/S` to delete the layout, alerts, search index and settings too.

## macOS

Open the `arm64` disk image for Apple silicon or `x64` for Intel.
Drag XenoNet to Applications and launch it from there.

Choose whether to open Desktop at login. You can also run the
[background service](always-on.md) at login so sessions can coordinate
while Desktop is closed. Closing the window leaves the menu bar icon
available.

To uninstall, choose Uninstall XenoNet from the app menu. The uninstaller
keeps your data unless you choose to remove it.

### Opening XenoNet the first time

The app is unsigned and hasn't been notarized by Apple. If macOS warns you
on first launch, verify the release source and disk image checksum before
deciding whether to open it. You can review the warning in System Settings
under Privacy & Security.

### Command-line uninstall

| Command | Effect |
| --- | --- |
| `/Applications/XenoNet.app/Contents/MacOS/XenoNet --uninstall` | Uninstalls silently and keeps your data. If XenoNet is running, it quits first. |
| `/Applications/XenoNet.app/Contents/MacOS/XenoNet --uninstall --purge` | Uninstalls, and deletes the layout, alerts, search index and settings. |

### What's different on a Mac

- XenoNet checks repos with git. If git comes from Apple's Command Line Tools and they aren't installed, XenoNet leaves repo status off, rather than opening the tools' installer each time it reads a repo. Run `xcode-select --install`, or install git with Homebrew, and restart XenoNet.
- Opened from Finder, apps get a bare `PATH`. XenoNet reads your login shell's `PATH` once at startup. So XenoNet and its terminal find `codex`, Homebrew and anything else your shell profile sets up.
- macOS asks before any app reads Documents, Desktop, Downloads or external drives. XenoNet asks only if your projects or sessions live there, or when you work there in its terminal.
