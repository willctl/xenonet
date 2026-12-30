# Development

## Commands

```bash
npm run app       # the desktop app (Electron) from source, as XenoNet Dev
npm run dev       # XenoNet Dev's service alone, with the UI at http://127.0.0.1:47842
npm run demo      # the same, with made-up data, at http://127.0.0.1:47841
npm run rust:bin  # the xenonet binary: the service, the command and the MCP servers
npm run dev:install  # macOS: XenoNet Dev.app in ~/Applications, running this checkout
npm test          # unit tests
npm run test:e2e  # end-to-end tests, on a hidden XenoNet Dev with made-up data
npm run drive -- launch shot:overview  # drive XenoNet Dev from a terminal (see below)
npm run lab -- status  # macOS: the lab, Linux cells to try other machines in (see below)
npm run dist      # the installers for this OS, in release/ (dist:win, dist:mac)
npm run lint:rust   # the layering check, formatting, clippy, docs and the dependency checks
npm run cargo -- test --workspace  # the Rust tests, golden files included, on the pinned toolchain (build the Xenolith programs first, as below)
npm run coverage:rust  # how much of the Rust core the tests run, crate by crate (see Coverage)
npm run formal    # the Quint model of feed delivery: scenarios, random runs, seeded bugs (formal/README.md)
```

## Shared libraries and Xenolith

The app and the fuzz targets use the same Git revision of
[XenoLib](https://github.com/willctl/xenolib). Paths under `crates/xenolib-*`
in the design references are relative to that repository. No local copy
is needed to build XenoNet.

For the service integration test, check out
[Xenolith](https://github.com/willctl/xenolith) beside XenoNet. From the
XenoNet root, build the two programs with Xenolith's pinned toolchain.

```sh
git clone https://github.com/willctl/xenolith.git ../xenolith
(cd ../xenolith/rust && cargo build --locked -p xenolith-cli -p xenolith-service)
npm run cargo -- test -p xenonet-service --test xenolith
```

The test looks for the release CLI before the debug CLI. If only the
debug directory has both binaries, or you built them elsewhere, select
a matching pair explicitly. In a POSIX shell, run these commands from XenoNet.

```sh
bin=$(cd ../xenolith/rust/target/debug && pwd)
export XENOLITH_RUST_BIN="$bin/xenolith"
export XENOLITH_SERVICE_BIN="$bin/xenolith-service"
npm run cargo -- test -p xenonet-service --test xenolith
```

CI and the lab use the commit
in `.github/workflows/ci.yml` and `scripts/lab/xenolith.sh`.

When changing XenoLib, run its tests there first. Update the Git revisions
in `Cargo.toml` and `fuzz/Cargo.toml` together, refresh both locks and run
`npm run lint:rust`. It checks the shipped schemas against the exact revision Cargo
fetched. XenoLib owns the network fixtures and protocol tests. XenoNet's
`xenonet-sources` tests compare the published rates in `integrations/`
with the model library. The cross-application tests run here only.

## How work runs

XenoNet is a prototype with one user, so the loop is local and quick. [AGENTS.md](../../AGENTS.md) has the full rules.

- While you build, run only the tests for what you touched: `npm run cargo -- test -p <crate>`, one test file, or one e2e spec.
- Before a push, run the whole suite once: `npm run cargo -- test --workspace`, `npm test`, `npm run lint:rust` when `crates/` or `adapters/` changed, and `npm run test:e2e` when the change reaches the page, the API or tokens.
- Land work on `main` in small Conventional Commits and push in batches. Open a pull request only for a change Will wants to read first.
- Don't wait on CI. It catches what can't run here (Windows-only code, paths refused from under an agent); fix what it finds in the next commit.
- Use [the lab](#the-lab) for changes that span machines.
- There is no backwards compatibility. Old networks, keys, tokens and state files are refused or ignored, and machines are set up again from scratch after a change to them.

## XenoNet Dev

The desktop app run from source is XenoNet Dev. It has its own settings, port, layout and search index, so it runs beside an installed XenoNet without writing over its files. Its port is 47842. The first run copies the installed XenoNet's layout. `npm run dev`, the service alone, uses XenoNet Dev's port and folders too.

XenoNet's service is the `xenonet` binary, built from `crates/` and `adapters/` with the Rust that `rust-toolchain.toml` pins (rustup installs it on the first build). XenoNet Dev runs the checkout's newer build of `target/debug/xenonet` and `target/release/xenonet`. `npm run app`, `npm run dev` and `npm run test:e2e` build it first; started any other way, XenoNet Dev says to run `npm run rust:bin` when there's none. The service runs on its own, as an installed one does, and keeps running when XenoNet Dev quits.

Connecting your agents from XenoNet Dev adds its own entries beside the installed XenoNet's, with its MCP server named `xenonet-dev`, and leaves the installed XenoNet's entries alone. Disconnecting takes away only its own. Whichever XenoNet connects next clears entries that point at a checkout that's gone. Terminals XenoNet opens don't pass on its own `XENONET_*` settings, so `npm run app` started in one runs as XenoNet Dev, not on the installed XenoNet's port.

XenoNet Dev picks up edits as you save them:

- The UI hot-reloads. `npm run dev` rebuilds it into `dist/` instead: reload the page to see a change.
- A change under `crates/` or `adapters/` takes a build: `npm run rust:bin`. XenoNet Dev sees the binary change, stops its service and relaunches onto the new one.
- A change under `electron/`, or to the `src/shared/` modules Desktop imports too, relaunches XenoNet Dev.app. If you started XenoNet Dev with `npm run app`, it prints a reminder to restart instead.

Vite keeps its prebundled dependencies in each checkout's `.xenonet/vite`, which git ignores. So worktrees that link `node_modules` don't share them.

### Linux and WSL2 checks

On a Windows host where application control blocks unapproved native scripts or executables, run XenoNet development tools, builds and tests inside WSL2 or Docker. Keep the source checkout in your normal projects folder. Install Linux dependencies from the Linux shell rather than reusing Windows `node_modules`.

Run Electron checks as a regular Linux user. A headless display needs Xvfb and a WebGL renderer. Use `XENONET_E2E_SHOW=inactive XENONET_SOFTWARE_RENDERING=1 xvfb-run -a -s "-screen 0 1920x1080x24" npm run test:e2e`. The screen holds Desktop's 1600 by 960 window, which Xvfb's default screen would narrow. Chromium's software renderer draws windows inside Xvfb's isolated display. Keeping them visible there prevents hidden-window frame throttling and stale captures. The renderer sandbox stays enabled, and installed app settings stay as they were. Each test port gets its own Electron profile.

CI runs the whole suite this way on Ubuntu 24.04, in the `e2e-linux` job of `.github/workflows/ci.yml`. Drawn in software, the map makes a frame every second or two, so the suite takes about 40 minutes on a hosted runner. The job runs it as four shards side by side, about ten minutes each. `scripts/e2e-shard.mjs` splits the files by their time on CI, from `test/e2e/timings.json`. `XENONET_E2E_SHARD=2/4 node scripts/ci-desktop.mjs` runs one shard, and `node scripts/e2e-shard.mjs --measure <log>` refreshes the timings from a CI log of the whole suite. A new test file counts as the median until it's measured, and the shard's log names it. With `XENONET_SOFTWARE_RENDERING=1` the tests' time limits stretch to match (`test/harness/software.js`). Ubuntu 23.10 and later keep unprivileged programs from making the user namespaces Chromium's sandbox needs, so Electron stops at launch with a message about `chrome-sandbox`. The job loads an AppArmor profile that allows them for the checkout's Electron alone, and its step shows how to do the same on your own machine.

For machines with many cores, `npm test -- --test-concurrency=4` keeps the unit suite's process count bounded. Review/export verification with a real OpenShell gateway is described in [Agent workflows](integrations.md#storage-and-verification). Its fixture makes no model or provider calls.

`npm run dev:install` puts XenoNet Dev.app in `~/Applications` and opens it. Then you can test the Dock, the menu bar and notifications without building an installer. XenoNet Dev.app is the Electron that `npm install` fetched, renamed and given XenoNet's icon, with a pointer to this checkout. So code changes never need a reinstall. Run `npm run dev:install` again after Electron updates, or if you move the checkout. To remove XenoNet Dev.app, drag it to the Trash.

## The page's Content-Security-Policy

The page runs under a Content-Security-Policy, set in `crates/xenonet-http/src/static_files.rs` for the service, and in `electron/lib/static.js` for XenoNet Dev's own frontend server and `vite.config.js`. Scripts load only from XenoNet's own server, with nothing inline and no `eval`, and the page connects only to that server. An inline script, an `eval` or a script from elsewhere won't run, so don't add one.

## The lab

`npm run lab` builds a lab of Linux machines on a Mac, each an [Adytum](https://github.com/willctl/adytum) Lima cell, with Lima 2.1.2, to try [a network across machines](network.md) against. Each cell runs Claude Code, the Codex CLI and a headless XenoNet, with made-up repos, and the cells share a LAN of their own.

`npm run lab -- check` checks that each cell's XenoNets answer, that the cell is walled off from the Mac, that only made-up names are in it, and that root comes only from the Mac.

[scripts/lab/README.md](../../scripts/lab/README.md) says how to build and use the lab. Signing in inside the cells, and joining them into a network, are yours to do.

## Developing on another computer

Claude Code and Codex can run on one computer while you develop XenoNet on another, such as a VM. The sessions' computer, where Claude Code and Codex run, keeps an installed XenoNet with every part. The other runs XenoNet Dev from the checkout. Two forwarded ports join them, both opened over SSH from the sessions' computer, so nothing listens on a network. Each port keeps its number on the other side, since XenoNet answers only to its own address:

```sh
# On the sessions' computer, its XenoNet (47840) reaches the other computer as 47840,
# and that computer's XenoNet Dev (47842) answers here as 47842.
ssh -N -R 127.0.0.1:47840:127.0.0.1:47840 -L 127.0.0.1:47842:127.0.0.1:47842 you@devbox
```

- **The page against real sessions.** On the other computer, `XENONET_UPSTREAM=http://127.0.0.1:47840 npm run dev` serves the page from the checkout and passes its reads to the installed XenoNet (`crates/xenonet-http/src/upstream.rs`). Only reads go through: anything that would change something there is refused, so a page in development can look but never act. Add `--demo` to keep the dev server's own service on made-up data. `XENONET_UPSTREAM` takes only an address on that computer, a forwarded port, and the installed service ignores it.
- **Sessions talking to XenoNet Dev.** On the sessions' computer, `xenonet connect --here --port 47842` adds XenoNet Dev's MCP server and hooks to Claude Code's and Codex's settings beside the installed XenoNet's, through that computer's own launcher. Asking XenoNet Dev itself would write the other computer's settings. While the forward is down, its hooks do nothing. `xenonet disconnect --port 47842` takes them out again.

What acts on the sessions' computer (opening a session in its app, handoffs, terminals in its folders, its credential store) stays with the installed XenoNet there.

## Building

- `npm run dist:dir` builds only the app, such as `release/win-unpacked/XenoNet.exe` or `release/mac-arm64/XenoNet.app`. On Windows, `npm run shortcut` puts a desktop shortcut to it.
- macOS builds are ad-hoc signed, and the package is unsigned. The build stops if a certificate signs either one, because a certificate carries its owner's name. To sign on purpose, with a Developer ID, set `XENONET_SIGN=1`. The build also stops if a packaged file contains your home folder's path.
- The terminal's native module ships one npm package per platform and CPU. The build fetches the one each app needs, so one Mac builds both the Apple silicon and the Intel app.
- The icon is drawn in code, in `electron/icons.js`, at every size from 16 to 256 pixels, with a macOS cut on Apple's icon grid. `npm run icon` regenerates it, along with the installer art for both platforms.
- The macOS tray (`tray/macos`) needs Swift (`xcrun --find swift`). `swift build` and `swift test` in `tray/macos` build and test it. `node scripts/tray-build.mjs [folder]` makes `XenoNet Tray.app` for both Mac CPUs, signed ad hoc. The Mac's release build makes its component archive (`scripts/component-build.mjs`).

[Install](install.md) says how to install what you build.

### Checking the tray

The service gives the tray its key only when the tray runs from `/Applications` or `~/Applications`, and a demo's home is its made-up world's. So to check a build against a demo on a spare port:

1. Start a demo service with its own runtime folder: `XENONET_PORT=48321 XENONET_STANDALONE=1 XENONET_INSTANCE=demo XENONET_RUNTIME_DIR=<folder> target/debug/xenonet serve --demo --dev`. Its first lines name the demo's home.
2. Copy the built `XenoNet Tray.app` to that home's `Applications`.
3. Open it with `open -n -a "<home>/Applications/XenoNet Tray.app" --env XENONET_PORT=48321 --env XENONET_RUNTIME_DIR=<folder> --env XENONET_TRAY_SNAPSHOT=<another folder>`. Opened that way, its parent is launchd, not your agent's shell.
4. `<another folder>/menu.txt` has the menu as text, and `icon.png` the icon. Write a menu item's title to `<another folder>/choose` to click it. `POST /api/dev/simulate` with `{ "kind": "needs-you" }` or `"actor-needs-you"` gives it something to show.

Opened from anywhere else, its menu says XenoNet didn't take it. macOS refuses notifications to an app in a temporary folder, so they're checked from a copy outside one. `XENONET_APPLICATIONS_DIR` points `xenonet service install` at another folder for the app, as `XENONET_SUPERVISOR_DIR` does the launch agents.

## Coverage

`npm run coverage:rust` measures how much of the Rust core the tests run, with cargo-llvm-cov. It runs `cargo test` instrumented, then prints each crate's lines and the share of its lines, functions and regions the tests ran.

- `-- --html` writes the report, line by line, to `target/llvm-cov/html/index.html`.
- `-- --no-run` shows the last run's numbers again, and `-- --json` gives them as JSON.

It needs cargo-llvm-cov and the pinned toolchain's llvm-tools:

```sh
cargo install --locked cargo-llvm-cov
rustup component add llvm-tools --toolchain 1.100.1  # the channel rust-toolchain.toml pins
```

Instrumented builds use `target/llvm-cov-target`. Measure coverage in the
workspace that owns the code. XenoNet reports its own crates and adapters.
Run the [shared crate checks](https://github.com/willctl/xenolib#verify-a-change)
in XenoLib.

## Fuzzing

XenoNet reads files, hook payloads, frames and requests that other programs write, so none of it can be trusted. `fuzz/` has fuzz targets for those readers, run with [cargo-fuzz](https://github.com/rust-fuzz/cargo-fuzz). It's a workspace of its own, apart from the one `crates/` and `adapters/` are in, because libFuzzer needs a nightly Rust. The pinned toolchain, `cargo deny` and `cargo shear` never see it, and `fuzz/run.sh` puts nightly's `cargo` and `rustc` first on the PATH, since the checkout's `rust-toolchain.toml` would otherwise pick the pinned stable one.

```bash
rustup toolchain install nightly
cargo install cargo-fuzz
fuzz/run.sh lines 1800      # one target for 30 minutes
```

`cargo fuzz list --fuzz-dir fuzz` lists the targets. Each one's file in `fuzz/fuzz_targets/` says what it reads:

| Target | What it reads |
| --- | --- |
| `json` | JSON as XenoNet parses and writes it |
| `lines`, `telemetry` | Claude Code transcripts and Codex rollouts, line by line, through each adapter's reader into the live map |
| `transcript_files` | Transcript files on disk: the session listing, the lenient normalizers, rollout pages, archived rollouts' Zstandard, stats |
| `schema` | Records checked against the vendor schemas, and read as XenoNet's own types |
| `native`, `sources`, `wiki` | The other apps' files (Gemini CLI, Copilot CLI, OpenCode, Cursor, numbat), Codex's app-server, git's output, plan usage, the shared context (`wiki`) |
| `base` | The text, OS, model and adapter helpers: JS's string functions, apply_patch texts, times, paths (XenoNet's and Node's, and the adapters' scratch zones), ids and git remotes, model names and prices, the log's scrubbing, the numbers the page shows |
| `http`, `hooks` | The service's routes, Claude Code's, Codex's and Grok Build's hook payloads, and the actor gateway |
| `state`, `misc` | What the page and the routes save for you (the layout, rules, picks, identities, the folders a scan found) in the store, component packages, tokens and the remote actors' requests |
| `tools` | What other tools print or keep: gh's and ssh's config, git's, ps, lsof, netstat, tmux, Codex's picks |
| `net_roster` | The network's chain entries, checked against a roster |
| `net_envelope` | Envelopes (`xenonet-net/2`): decoded, opened for one machine and checked against the chain and the entry inside, and live ones read from one host's connection |
| `net_bodies` | The bodies the engine takes from other machines, read back through the engine's driver |
| `net_svc` | Services through the network: the paths, requests, answers, addresses and headers a host checks before it passes a request to a service it published, and before a program gets the answer |
| `a2a_rpc` | A2A's JSON-RPC requests and its event streams |
| `feed_decode` | A machine's feed entries (`xenonet-feed/1`), decoded and offered to a receiver in any order, repeated, dropped or changed |

The network's targets build well-formed envelopes, entries and requests from a made-up network with fixed keys, then change them, so a run reaches past the signature checks. They fail if a changed envelope or request is ever taken.

`fuzz/run.sh` keeps what a target learns in `fuzz/corpus/<target>` and reads the seeds in `fuzz/seeds/<target>` too. A crash is saved in `fuzz/artifacts/<target>`. Run the target on that file alone to see the crash again, and `cargo fuzz tmin --fuzz-dir fuzz <target> <file>` makes it smaller. The corpora and crashes stay out of git.

Fix a crash where it starts, and add a unit test with the smallest input that showed it, in the crate that had the bug. The fuzz crate needs nightly, so it holds no tests of its own. The seeds come from the test fixtures and the demo's made-up world as the map's golden test froze it (`crates/xenonet-state/tests/fixtures/golden-world/`), never from real sessions: `node fuzz/seed.mjs` writes them again, and stops if one would hold this machine's home folder.

## Driving XenoNet from agents, scripts and tests

Installed XenoNet and XenoNet Dev both have a control channel, so an agent or a script can launch Desktop, act on it and see it the way you would. Development copies also offer simulation and evaluation for tests. Use the demo to check a change to XenoNet. Agents can operate the installed console for everyday work. [Components](components.md) explains the production MCP setup.

The control channel operates the console. The engine that connects sessions to each other is a separate MCP server, `xenonet mcp`. See [Sessions working together](agents.md).

- Agents can use the control channel through the `xenonet-console` MCP server's tools, including navigation, search, screenshots, terminals, themes and updates. Installed Tools omit `eval` and `simulate`, which are only for development. `actors` includes the programs waiting for an Allow, and how each token stands. `needs_you` reads the Needs you queue and shows, opens or dismisses an item, but never allows or denies one. `feed` is the activity feed. `machines` reads the load panel and opens, filters and closes the Machines view, whose machine chips are the Filters chips. `app_folders` reads the folders each app is read from and opens their panel, but never adds or removes one. `mcp_info` opens a shared system's metadata, tools and context catalog without executing tools. `environment` changes the surroundings independently of the theme. `look` draws the panels solid, without the glass blur behind them, or as glass again (`state.look`).
- `.mcp.json` registers these tools for Claude Code, which asks you once to approve them. `.codex/config.toml` registers them for Codex, in a trusted project. Both start `node scripts/xenonet.mjs mcp console`, which runs the checkout's newer build of the binary and builds one when there's none. Start Claude Code or Codex in the repo's root folder.
- From a terminal, `xenonet console <steps>` runs the same actions one after another, for example `xenonet console launch select:atlas-api shot:atlas`. `npm run drive -- <steps>` does the same. `xenonet console --help` lists the steps.
- XenoNet Dev keeps a log of what you do in it, as the same steps. Selecting a node, a palette command, a session's stats, a theme and a film all go in the log. `xenonet script record --instance dev > tour.json` saves it, and `xenonet script run tour.json` plays it back, in any instance, shown or hidden.
- A script is a JSON list of steps, written as strings such as `"select:atlas-api"`, or as objects such as `{ "op": "select", "args": [...] }`. Any driver method is a step. For anything else, a script can be a JS module whose default export gets the instance and a `step` function.
- `npm run test:e2e` drives a hidden XenoNet Dev with the demo's data through the same channel, in about five minutes. Run it before you send a change to the UI. A failing test saves a screenshot of what it saw to `.xenonet/`.
- Starting the service at login is tested without the machine's own launchd or systemd. `XENONET_SUPERVISOR_BIN` names the `launchctl` or `systemctl` the `xenonet` command runs, and `XENONET_SUPERVISOR_DIR` the folder the launch agent or unit goes in. `test/e2e/background.test.js` points both at a made-up supervisor in a temporary folder.
- `npm run test:real` checks, on a real Mac, that Grok Bot and Muse message each other through XenoNet Dev (the dev instance), through the actor gateway, or with `XENONET_REAL_ROUTE=local` from commands their apps run. It needs both apps signed in, you at XenoNet's window to set up the gateway and connect each, and someone to ask Grok Bot and Muse to do what it prints. It only reads XenoNet's state. `XENONET_REAL_PORT`, `XENONET_REAL_WORD` and `XENONET_REAL_MINUTES` change where it looks, the word the messages carry and how long it waits.
- The end-to-end tests drive it from JS with `test/harness/control.js`, the client for the control channel.

### Waiting and screenshots

Every action waits until the view has settled, then returns the new state, so nothing sleeps for a fixed time. The view has settled once the layout has cooled, the camera has stopped and any gathering has arrived.

A screenshot waits the same way. It also holds every ambient animation still, including the sky, the sonar, the sweep, sparks and CSS animations, and keeps the actors where they are, so two shots of the same state match. Screenshots work while the window is covered, unfocused or hidden. They land in `.xenonet/`, which git ignores.

The map draws at a pace, not at the display's rate (`src/render-budget.js`): 60 frames a second while something moves, 30 at rest, 20 at rest behind another app, and none while nobody can see the window, unless a recording needs every frame. While the control channel has a request in hand, and for two seconds after, the window counts as driven and draws even while hidden or covered, so the view settles and screenshots show it. `state` says how the map is drawing (`render`), and the driver's `render` counts the frames it draws over a second or more. `npm run bench:gpu` measures what that costs the machine in each window state, and `npm run bench:gpu -- --plain` with plain panels, the palette's setting that draws the panels without their glass blur.

### Instances

Development instances each have their own settings and port, so they run beside installed XenoNet and each other.

| Instance | Data | Port | Window, when an agent starts it |
| --- | --- | --- | --- |
| `dev` | Your sessions | 47842 | Shown without taking focus |
| `demo` | Made-up projects and sessions | 47841 | Shown without taking focus |
| `test` | The demo's, for `npm run test:e2e` | A spare one for each test run, or else 47843 | Hidden, with no sound, notifications or tray icon, and no reloading as you edit |
| `film` | Your sessions, for `xenonet film` | 47844 | Hidden like `test`, so a film renders while you work |
| `installed` | Your sessions | 47840 | The installed Desktop; its service keeps running when the window quits |
| `showcase` | Made-up projects and sessions | 47845 | Frozen for the [public demo recording](showcase.md) |

Agents and `xenonet console` use `demo` unless told otherwise, so nothing private ends up in their screenshots. Opened from the Dock or with `npm run app`, XenoNet Dev is `dev`. `XENONET_INSTANCE` picks another instance. `XENONET_SHOW=inactive` or `XENONET_SHOW=hidden` starts the window the way an agent does.

### Calling the local API

Every `/api/` route but `/api/health`, the Spotify sign-in's return and Claude Code's HTTP hooks takes a credential, and answers 401 without one. Each start of a service writes a new one to `api-<port>.cred` in the runtime folder, readable only by your account: `runtime/` in XenoNet's state folder (`~/Library/Application Support/XenoNet/runtime/` on a Mac), or `XENONET_RUNTIME_DIR`. Every instance writes there, by its own port. Send it as `x-xenonet-credential`:

```bash
cred=$(cat ~/Library/Application\ Support/XenoNet/runtime/api-47841.cred)
curl -s -H "x-xenonet-credential: $cred" http://127.0.0.1:47841/api/graph
```

The `xenonet` command, the MCP servers, the hooks and the e2e harness (`apiCredential` in `electron/lib/components/runtime.js`) read it themselves. The page uses the window's key instead, as a cookie Desktop sets. What each route takes is its row in the rules table (`crates/xenonet-http/src/routes/rules.rs`): the file alone reaches the map and the window's settings, while transcripts, search and the engine's state also need the window, your own terminal, or a session named in `x-xenonet-agent` whose process passes the check. Under an agent, those reads are refused, and so is anything that's yours. [Authorization](../design/authorization.md) has the callers and the table.

### Keys and your identity in development

The installed XenoNet and the `dev` instance use the machine's own keys: the Secure Enclave and Touch ID on a Mac, Windows Hello, polkit or a passphrase elsewhere. Every other instance (`demo`, `test`, `film`, `showcase`, and any `XENONET_INSTANCE` of your own) gets fake keys (`xenolib_keys::Fake`): key files in its own state folder and a presence check that answers yes, so nothing ever prompts or touches the hardware. Use those to try acts that ask you. In `dev`, an act that asks you shows the real prompt, so leave it to the person.

The person's keys live in `identity/` in the instance's state folder: the root key (`root.json`) and, where they are files, the device and machine signing keys (`device-sign.key`, `machine-sign.key`). Everything else XenoNet keeps of the person and the network is in the instance's one store, `xenonet.sqlite` in its state folder: the person's chain, the other people's chains, the presence blocks taken and the token roots' certificates. XenoNet Dev's `dev` instance has its own, apart from the installed XenoNet's, so its identity and the tokens it mints are its own. There's no upgrade path between builds: when a change to the store, the chains or the tokens lands, delete a test instance's state folder and set it up again.

A fake's person says so in its chain (`"throwaway": true` in entry 0), and a machine takes no person chain of the other kind: a test instance never adopts a real person's, nor a real XenoNet a test one. That is an accident guard (an agent as you can make unmarked chains anyway); a `demo`, `test`, `film` or `showcase` instance whose state predates the mark has an unmarked own chain and its network won't open (`mixed-kind`): delete its state folder. What keeps a test machine from your identity is that it is a different program.

### Test machines without a person (`xenonet-throwaway`)

Forming a network is yours, so an agent can't do it. For test machines in Linux containers there is `xenonet-throwaway`, the same service built with `cargo build -p xenonet-cli --features throwaway --bin xenonet-throwaway`. The feature is `throwaway` of `xenonet-http`, forwarded by `xenonet-service` and `xenonet-cli`, so only that program has the route opening and the gate. Build it with `--bin xenonet-throwaway`, never without `--bin`: a feature build without it rewrites `target/debug/xenonet`, which XenoNet Dev runs. No release build has the feature; `scripts/throwaway-rule.mjs` fails the layering check, from what `cargo metadata` parsed, when anything but the three wiring entries names it, and `npm run lint:rust`, which CI runs once, on Linux, tests the feature and checks which program holds its marker. It runs on Linux only, and starts only with `XENONET_INSTANCE=throwaway`, `XENONET_THROWAWAY=<run id>` and a `XENONET_STATE_DIR` that is empty (a new run) or that run's own. The first start writes `throwaway.json` there (run id, an end time 12 hours on, or `XENONET_THROWAWAY_HOURS`, and the ids of the run's keys); the service exits at the end time, and `xenonet serve` refuses a folder that has the file. In it, the local API credential alone creates, joins, invites, approves, leaves and removes (`THROWAWAY_ROUTES` in `crates/xenonet-http/src/routes/rules.rs`), with the run's own file keys and a presence check that answers yes; actors, delegation, relays, mailboxes and everything outside `/api/net/*` stay as they are. [The design](../design/test-identity.md) has the gates and why they hold.

### Launching and quitting

If a copy of XenoNet Dev is starting or quitting, `launch` waits for it.

A demo or test copy can get stuck, holding the instance's lock without answering. `launch` ends such a copy by itself, since its data is made up, and says so.

`launch:restart`, or `restart` on the tool, quits a running copy first. It also ends a stuck copy of any instance, `dev` included.

`quit` returns once XenoNet Dev has exited. A copy still there 20 seconds after its server went is killed. For the `test` instance, that takes its whole process tree: the app, its GPU and network processes, and the service it started, with what they started. Left behind, these keep running, and the GPU process can keep a core busy. The answer lists them as `ended`. The tree is read with `ps`, so this is on macOS and Linux. Other instances, and anything on the ports 47840 to 47842, never get this: there `quit` kills the app's process alone, as before.

### How the control channel works

The page has a driver, `src/driver.js`, that acts in XenoNet's own terms, such as "select this project". The desktop app's main process, `electron/control.js`, calls the driver and takes screenshots with `capturePage`. It sends real keyboard and mouse input through the window's own DevTools Protocol session, so a click goes through the map's own hit-testing.

Requests reach it as `POST /api/dev/control` on the instance's server, which relays them. Only XenoNet Dev's server relays them: every other XenoNet answers 503, that it has no window to control. The route has the API's protections: `127.0.0.1` only, the `Host` check, no cross-origin requests, and JSON only.

### Simulating rare states

`POST /api/dev/simulate {kind, a, b}`, which the `simulate` tool calls, puts sessions into rare states so you can check the visuals. It works on the dev server only.

- `needs-you`, `collision`, `stuck`, `wiki-write`, `turn-end` and `doctor` put sessions into those states. `wiki-write` is a session writing to the shared context, and `doctor` is a problem the doctor found. `clear` undoes them. Without session ids, XenoNet picks the most recently active sessions.
- `actor-spawn`, `actor-edit`, `actor-message`, `actor-online` and `actor-offline` have an actor act on a node, so you can see it react and beam there. `a` is the actor, by default the first one that isn't you, and `b` is the node.
- In the demo and test instances, whose data is made up, `actor-request` has a made-up program ask to be an actor, so its card shows. `actor-needs-you` has an actor wait on you with a made-up question, until `clear`. `actor-tunnel` gives an actor a made-up connection through a tunnel, drawn as an open gate between it and the map, `actor-tunnel-down` shuts the gate, and `actor-read` sends a read through it. `a2a-agent` makes up an A2A agent XenoNet calls, with work the session `a` handed it, and `a2a-sign-in` one that asks you to sign in, both until `clear`.
- `host-offline`, `host-online` and `host-skew` change how another machine on the map stands, with `a` as its id. For `host-skew`, `b` is how many milliseconds its clock is off.
- The `net-…` kinds make up a [network across machines](../design/network.md), with other machines and their agents, for the Network panel, the attention strip and the message box. `net-none` is this machine on its own. `net-founder` has this machine start the network, with two more machines, one of them offline, and on laptop a session waiting on you with a question and another that seems stuck. `net-member` has this machine join one another machine founded. `net-away` has studio, the founder, away, with what's for it held. `net-invite` has an invite open, `net-mismatch` a machine that sees another list of the network's machines, and `net-remote-waiting` an agent on another machine waiting on you. For `net-founder` and `net-remote-waiting`, `a` is the machine you're at, and `b` `titles-only` has the other machines share titles only. For `net-founder`, `b` `ask` has a run on laptop wait in Needs you for your Allow or Deny on a permission prompt, and `b` `ask-env` one whose command may read the run's environment, with the warning its Allow card shows. A session on another made-up machine opens its transcript and stats through the window, with one of this machine's own sessions standing in, as a window read over svc/2 answers (a 403 for a transcript with `titles-only`). Any `net-…` kind but `net-none` takes `b` `networks`, which puts this machine in a second network, `work`, too, with nothing shared into it yet, for the panel's Networks, sharing and relays. Each other machine has a made-up load of its own (`GET /api/system?hosts=1`), so the Machines panel's sums aren't this machine counted twice. While one runs, the made-up network answers the network's routes from the window, so Add a machine shows an invite's line, and a message to one of its agents is held for it while its machine is away. `clear` ends it. The `network` tool, and the driver's `network` and `messageAs`, read and drive the panel and the message box.

### Other ways in

- In dev builds, `window.__xenonet` holds the scene, the panels, the audio and the driver. `?raf-shim` in the page's address keeps rendering going in hidden browser tabs.
- Generic browser tools can attach too. Start XenoNet Dev with `XENONET_CDP_PORT=9333`, then point Playwright MCP or Chrome DevTools MCP at `http://127.0.0.1:9333`. Playwright MCP takes the address with `--cdp-endpoint`, and Chrome DevTools MCP with `--browserUrl`. Neither officially supports Electron, and neither can see inside the map's WebGL canvas, so prefer the tools above.

## Layout

XenoNet is one core with several ways in: the console, the desktop app, the HTTP API, the `xenonet` command and the MCP servers. The core, the service, the command, the hooks and the MCP servers are the `xenonet` binary, built from `crates/` and `adapters/`. Desktop (`electron/`) and the console page (`src/`) are JS, and reach the core through the service: the HTTP API on 127.0.0.1 and the component service's socket.

The console page and Desktop share the modules in `src/shared/`, which have no Node in them. The Rust's data that comes from them is written by scripts: `node scripts/apps.mjs` writes `crates/xenonet-adapter/src/apps.json` from `src/shared/apps.js`, and `node crates/xenonet-console/themes.mjs` writes `crates/xenonet-console/src/themes.json` from `src/shared/themes.js`. Each has a `--check`, which a test runs.

### `crates/` and `adapters/`

`crates/` and `adapters/` are the Rust core, one cargo workspace that builds the `xenonet` binary. [Rust core](../design/rust-core.md) lists every crate, its job and what it may depend on. In short: the model and formats (`xenolib-text`, `xenolib-model`, `xenonet-schema`), keys, chains and authorization (`xenolib-id`, `xenolib-log`, `xenolib-authz`, `xenolib-keys`), the machine (`xenolib-os`, `xenonet-blocks`), the registry (`xenonet-adapter`), the one store (`xenonet-store`), the domains (`xenonet-sources`, `xenonet-state`, `xenonet-engine`, `xenonet-actors`, `xenolib-net`, `xenonet-saved`, `xenonet-door`, `xenonet-components`, `xenonet-doctor`), the demo's world (`xenonet-demo`), the local protocol (`xenonet-api`), the surfaces (`xenonet-http`, the local HTTP API on `xenonet-api` alone; `xenonet-mcp`; `xenonet-console`), and the composition root (`xenonet-service` and `xenonet-cli`, whose `serve()` composes with `crates/xenonet-service/src/compose/`, which holds the engine's runtime, remote actors' cores and the integrations). `node scripts/rust-layers.mjs --report` lists each crate's class and dependency count.

`adapters/` holds one crate per platform: Claude Code, Codex, Grok Build and OpenCode; the readers of Cursor's, Gemini CLI's and Copilot CLI's records; the actor products Hermes Agent, Grok Bot and Muse; and three that serve every platform: `acp`, the ACP client that starts and drives Grok Build and Hermes Agent sessions, `a2a`, outbound A2A actors, and `git`, which reads checkouts. `modelproxy` is the credential proxy for confined runs, which knows two model APIs and nothing uses yet. Each implements `xenonet_adapter::Platform`: how its processes are told apart, how live delivery reaches its sessions, how it's connected, its readers, its doctor checks, and for an actor product its observer (`xenonet_adapter::observe`). `adapters/all` (`xenonet-platforms`) is every adapter, which the binary installs at start. The core asks `xenonet_adapter::platforms()` and never names a platform itself: `npm run lint:rust` fails when a core crate depends on a surface or an adapter crate or holds a registry id literal, or a crate leaves its class's limit on internal dependencies (`scripts/rust-layers.mjs`; `node scripts/rust-layers.mjs --report` lists every breach and each crate's count without failing). [Rust core](../design/rust-core.md#the-layering) has the classes.

Golden files hold its contract with the outside, and the Rust tests replay them. One changes only when the behaviour should, and the commit says why:

| Golden files | What they pin | Test |
| --- | --- | --- |
| `crates/xenonet-mcp/tests/golden/` | The MCP servers' answers (`xenonet mcp`, `mcp assistant`, `mcp console`): the probe, the handshake, `tools/list` with every schema key for key, and refused calls | `crates/xenonet-cli/tests/mcp_contract.rs`, against the `xenonet` binary |
| `crates/xenonet-cli/tests/golden/` | The HTTP API's reads and the command's output, over the made-up home in `tests/fixtures/home/` | `crates/xenonet-cli/tests/golden.rs` |
| `crates/xenonet-state/tests/golden/` | What XenoNet makes of a fixed world (`tests/fixtures/golden-world/`, with its clock and mtimes in `manifest.json`): the live state and history, each session's stats, search, the map's refresh (`state.json`: the map, identities, projects, repos and the saved state, through `MapState` with its clock and ids fixed and git answered from the fixture) and the projects scan | `crates/xenonet-state/tests/golden.rs` |
| `crates/xenonet-service/tests/fixtures/gateway.json` | The actor gateway's answers to 69 requests, byte for byte: the status, the headers that matter and the body | `crates/xenonet-service/tests/gateway.rs` |
| [XenoLib fixtures](https://github.com/willctl/xenolib/tree/main/test/fixtures/net) | The network's keys, chain, envelopes and sealing, as known answers | [`xenolib/crates/xenolib-net/tests/known_answers.rs`](https://github.com/willctl/xenolib/blob/main/crates/xenolib-net/tests/known_answers.rs) |

`schemas/` holds the JSON Schema of every record XenoNet reads or writes. XenoNet's own are written from the types in [`xenolib/crates/xenolib-model`](https://github.com/willctl/xenolib/tree/main/crates/xenolib-model) (in XenoLib, `XENONET_SCHEMAS_WRITE=1 cargo test -p xenolib-model` rewrites them, and the same test fails when a file is stale); the vendors' under `schemas/vendor/` are hand-kept. `crates/xenonet-schema` checks against them, and so do the page's tests (`test/harness/schema.js`).

### `src/`

`src/` is the console page.

| Files | What they cover |
| --- | --- |
| `scene.js`, `nodes.js` | Drawing the 3D map |
| `fx.js` | The textures, lines, sky and shaders the map uses |
| `looks/` | Drawing the stars, the floor, the sweep, the sonar, the lines between nodes and the actors' forms, in each theme's styles |
| `actors.js`, `actors-model.js` | The actors' layer |
| `hosts.js`, `hosts-draw.js`, `network-map.js` | Other machines' constellations in a network, drawn from their presence |
| `framing.js` | Where the camera stands to frame the map |
| `hud.js`, `telemetry.js`, `actor-spend-view.js`, `alerts.js`, `needs-you.js`, `modals.js`, `palette.js`, `replay.js`, `terminal.js`, `identities.js` | The panels around the map. `actor-spend-view.js` has Token use's rows of spend by actor. |
| `export-panel.js`, `poster.js`, `poster-draw.js`, `mark.js` | The export panel, and posters of the day: the preview, the sizes, what an export reveals, and the mark |
| `connect.js` | The panel for connecting Claude Code, Codex and Grok Build |
| `background.js` | The Background service panel, and Desktop's offer of it during setup |
| `network.js`, `network-model.js`, `network-person.js` | The Network panel (Network settings, Add a machine) for a network across machines, and the words for it, which the attention strip shares |
| `doctor.js` | The panel for XenoNet's doctor |
| `stats.js` | The panel for a session's stats |
| `system-panel.js`, `machines.js`, `machines-model.js` | The load panel (This computer, or Machines in a network), the Machines view it opens, and the network's sums and each machine's part of them |
| `film.js`, `film-cards.js` | Films of the day, and their cards |
| `root.js` | The panel for changing the projects folder |
| `app-folders.js` | The panel for the folders Claude Code and Codex are read from |
| `themes-ui.js`, `theme-switcher.js`, `theme-gallery.js` | Themes from the palette |
| `actors-panel.js`, `actor-inspector.js`, `actor-requests.js`, `gateway-panel.js`, `wake-panel.js`, `remote-panel.js`, `remote-views.js` | The Actors panel, an actor in the inspector, the programs asking to be one, the actor gateway, how actors are woken, and remote connections and their views in the panel |
| `ambient.js`, `sound-space.js` | Music and sound effects, and where on the map each sound comes from |
| `oplog.js` | What you do, kept as steps |
| `you.js` | What you do at the console, told to XenoNet with the window's key |
| `theme.js` | Applying the theme before anything is drawn |
| `driver.js` | Driving it all for the control channel |

### `electron/`

`electron/` is the desktop app.

| Files | What they cover |
| --- | --- |
| `main.js` | The window, and starting or connecting to the service |
| `service-runtime.js`, `service-client.js`, `service-pty.js` | Which `xenonet` binary runs the service, getting the components ready through it, Desktop's connection to the service, and the terminal drawer's shells, which live in the service |
| `tray.js`, `icons.js`, `preload.cjs` | The tray, the icons and the preload bridge |
| `trust.js` | The only page the app answers |
| `login.js` | Opening Desktop at login |
| `background.js` | Starting the service at login, through the `xenonet` command |
| `updates.js`, `notifications.js` | Checking for and installing updates, and showing notifications |
| `shellenv.js` | The login shell's `PATH` |
| `mac.js` | The macOS menu bar, the first run and the uninstaller |
| `theme-menu.js` | The Theme menu in the tray and the menu bar |
| `control.js`, `keys.js` | XenoNet Dev's control channel |
| `recorder.js` | Recording the window to an MP4 |
| `desktop-server.js` | XenoNet Dev's frontend server, with Vite for hot reload |
| `lib/` | The Node modules Desktop runs itself: its folders and paths (`dirs.js`, `paths.js`), its log, XenoNet Dev's instances, actor tokens and token files, the page's static files, and the component service's client (`lib/components/`). Installing and updating the components is the binary's: `lib/components/run.js` runs `xenonet components` (`ready`, `runtime`, `updates`, `update`), with the binary a bundle carries beside its packages, or the launcher's |

### `scripts/`

`scripts/` has build and development tools:

- `xenonet.mjs`, which runs the checkout's newer build of the binary (`npm run drive`, and the xenonet-console MCP server)
- `cargo.mjs`, `rust-bin.mjs`, `rust-lint.mjs`, `rust-layers.mjs`, `rust-coverage.mjs`, `rust-release.mjs`: cargo on the pinned toolchain, the binary, the lint checks, the layering check, coverage, and a release's binary
- `formal.mjs` (`npm run formal`), the Quint models in `formal/` on the pinned Quint version
- `apps.mjs`, which writes `crates/xenonet-adapter/src/apps.json` from `src/shared/apps.js`
- `gpu-bench.mjs` (`npm run bench:gpu`), what the console costs the machine on a Mac: GPU time, frame time, and the CPU and memory of Desktop and the service, with the window at rest, turning, busy, behind another app, covered, minimized and hidden, beside the machine's GPU use without XenoNet
- `bench-service.mjs` (`npm run bench:service`), the service's own timings
- `bench-history.mjs`, a made-up history of Claude Code and Codex sessions in a folder of its own, from a few hundred sessions to a few thousand, with long ones, subagents and files that keep growing, for measuring the service at scale
- `dev-install.mjs`
- `dist.mjs`, `component-build.mjs`
- `builder-hooks.mjs`, the build hooks
- `lab/`, the lab
- `demo/`, OpenCode sessions messaging each other through a XenoNet from the checkout, with the tools it gives them (see [OpenCode sessions messaging each other](opencode-messaging.md))

### `tray/`

`tray/macos/` is XenoNet Tray, the macOS menu bar app, a Swift package. `Sources/TrayCore` has what it knows without AppKit: the tray API's types, where the service is, the menu, and the event stream's format. `Sources/XenoNetTray` is the app. Its tests decode the fixtures in `test/fixtures/tray`, which the Rust tests check against the tray's schemas.

### `test/`

`test/` has the unit tests of the page, Desktop and the scripts (`npm test`), `test/e2e/` the end-to-end tests, which drive a hidden XenoNet Dev through `test/harness/control.js`, and `test/real/` the checks that need real apps.
