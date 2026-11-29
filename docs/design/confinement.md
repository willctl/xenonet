# Confinement

XenoNet confines work through [Adytum](https://github.com/willctl/adytum), a Rust library in its own repository (one crate, `adytum`) that makes sealed cells (Lima VMs, OpenShell sandboxes) and enforces walls between them. XenoNet decides who may run what. Adytum makes the cell and keeps the wall. Adytum depends on nothing of XenoNet's.

Related: [authorization](authorization.md), [rust-core](rust-core.md) (the layering), [integrations](../guide/integrations.md) (OpenShell jobs).

## What uses Adytum

| Where | What it takes from Adytum |
|---|---|
| `adapters/acp` (agent starts over ACP) | `adytum::exec`'s `Spawned`. The agent starts with an empty environment plus the variables the start names, in its own process group. Stopping it kills the group. On Windows a job object kills the tree. |
| `xenonet-service`'s one-shot runs (`compose/runtime/runs.rs`) | `Spawned` too, with the turn's deadline. The pid is recorded at spawn, output is logged live, and a stop kills the group. |
| `xenonet-service`'s OpenShell jobs (`compose/integrations/openshell.rs`) | `adytum::openshell` (the `openshell` feature). It provides each command's argument list, the native or WSL profile, the policy file's hash, the `policy_denied` check and sandbox names. XenoNet keeps the job records, the confirm-before-upload step, retrieval and reviews. |
| `xenonet doctor`, cells group | `adytum::doctor` (the `doctor` feature): it reads the machine and its findings become the check's verdict, where the `adytum` command is installed. |
| `xenonet-engine::confine`, `xenonet-service::cells` | The `cell` confinement level, below: `Wall` in the engine; `adytum::Cells` with `adytum::SystemDrivers` and `adytum::lima` (the `lima` feature) in the runner, which makes each cell as `Kind::Lima` and runs its commands through `Cells::driver_of`; `adytum::testing`'s `FakeDriver`, which is also the `Drivers`, in its tests. |

`scripts/rust-layers.mjs` holds the rule:
- The workspace lists `adytum` with no features: its types, wall rules and process runner, a library any crate may use.
- Only `xenonet-service`, `xenonet-cli` and `xenonet-doctor` turn on its features (`lima`, `openshell`, `doctor`), and `testing` only in dev-dependencies.
- Eidolon's crates are used only by `xenonet-service` and `xenonet-cli`.

The engine reaches a cell through a trait, as it reaches platforms.

## The `cell` level

A start can be confined at one of three levels, which `xenonet_authz::Confine` names and the person signs:
- `off`;
- `vendor`, the harness's own sandbox ([sandboxed starts](../guide/sandbox.md));
- `cell`, a sealed Adytum cell behind the start's wall.

A missing level is refused, never defaulted, and only a `cell` start has a wall. The engine's rules for a cell are in `crates/xenonet-engine/src/confine.rs`. Each refusal has its test.
- The wall is the starting identity's own: `wall_`, a slug of the identity id, `_`, then the first 16 hex digits of the id's SHA-256.
- The cell gets `PATH` and `HOME` (guest values) plus `LANG`, `LC_ALL`, `LC_CTYPE`, `TERM`, `TZ` and `NO_COLOR`, and nothing else. A value or argument holding the host's home path is refused.
- The project folder's path is resolved before any check:
  - Refused: a symlink at the top, the home folder or any folder holding it (in any letter case on macOS and Windows), dot folders and `Library` under home, and Adytum's and XenoNet's own folders.
  - The plan keeps the folder's device and inode, and a folder swapped before the run is refused.
- An app runs in a cell only if the cell's image has a Linux build of it. Otherwise it is refused in words.

The runner is `crates/xenonet-service/src/cells.rs`. It works in these steps:
1. Copy the project into a staged copy that leaves out `.env`, `.env.*`, `.git/config` and every symlink or special file.
2. Make a sealed cell: no mounts, no ports, no secrets.
3. Copy the staged project in, and run the program under `env -i` in the copy. The cell's user makes the program's home and writes the copy, so it owns both.
4. Bring results back only into a fresh folder of its own. A result holding a link or a special file is refused and removed.
5. Remove the cell, also when the run fails or panics. A cell that can't be removed is an error.

Every create, start and remove goes through `adytum::Cells`, which records it in Adytum's ledger first. `CellRunner::reconcile_now` settles the ledger.

Inside a Lima cell, Adytum's boot-time provisioning keeps the wall:
- Commands run as the `cell` user, which has no sudo.
- An nftables guard on output and forward drops traffic to the host (`192.168.5.2`, `host.lima.internal`, the gateway) and to private ranges, the host's LAN address included. DNS to Lima's resolver still works.
- The internet stays open.

The live test `crates/xenonet-service/tests/cells_live.rs` (`ADYTUM_LIVE=1`) checks each of these against a real VM.

## What is wired

The level is on the start request and on the signed `Act::Start`. `xenonet_authz::Confine` is the one type for it: `Off`, `Vendor { domains }` or `Cell { wall }`. The act's hash covers the level, the domains and the wall. `Off` hashes as no field at all, so what an older sender signs still verifies, and both are refused for anyone but the person. The engine's `ConfineAsk` is what a request says, which never holds a wall.

- A start from anyone but the person needs `vendor`. `off`, `cell` and a missing level are refused by `xenonet-authz`, and the service holds the same rule again.
- A `cell` start from anyone but the person is refused in words until walls have keys of their own (below). Domains for a start that isn't the person's stay limited to the list the person sets with `xenonet runs domains`.
- The wall of a `cell` start comes from the identity that signs it, never from the request: a request that names a wall is refused. The machine that runs the start builds the act with `wall_for_identity` of the signer's id taken from the authority the start carried, so the signature covers that wall and no other, and `check_wall` holds a cell plan to it.
- A `cell` start from the person's own console on this machine runs Claude Code once in a cell ([below](#a-run-in-a-cell)). From a session, an actor, an intent, a delegation or another machine it is refused in words.

Still to come before a `cell` start can come from anyone else, or stay up between turns:
- `keep` is the owner's choice, and a kept cell is bound to its wall;
- walls have keys of their own (below).

## A run in a cell

A `cell` start of Claude Code is one turn, run once in a cell, whose changes come back for the person to look at. It is not a session: nothing is resumed, copied, woken or messaged afterwards. What it needs is held in a cell prepared ahead of time, and what it does is kept as a record of XenoNet's own.

**Who and where.** Only the person's own start, from their own console on this machine, for Claude Code, on macOS or Linux (Adytum's Lima cells). A session, an actor, an intent's run, a delegated start or one asked for from another machine is refused in `run_here` and again where the start comes in. Codex and Grok Build in a cell are not built.

**The prepared cell.** `xenonet cells prepare` makes `adytum-xn-ready-<16 hex of the wall>` behind the person's wall, from the pinned image, and replaces any that is there. As root, through Adytum's privileged exec, it installs `bubblewrap`, `socat`, `git` and `ca-certificates`, an AppArmor profile that lets `/usr/bin/bwrap` have its user namespace (Ubuntu 24.04 keeps one from a program no profile names), and the wrapper at `/usr/local/libexec/xenonet-cell-run` (root-owned, 0755); it checks `kernel.yama.ptrace_scope` is 1 or more. As the cell's user it runs Anthropic's installer (`curl -fsSL https://claude.ai/install.sh | bash`), reads `claude --version`, and stops the cell. It signs in to nothing and never starts the cell again. The steps are argument lists in `crates/xenonet-service/src/cells/prepare.rs`. The record it keeps beside Adytum's ledger (`xn-ready/<wall>.json`) is what `xenonet cells` and the doctor read; it holds the cell's name, Claude Code's version and the SHA-256 of the wrapper it wrote and of the settings the code writes for a reference run. A run, and the start before it, refuse a cell whose record differs from what the current code writes (or has no hashes), naming `xenonet cells prepare`. A lock file keeps the two apart: prepare holds it while it works, and a run holds it while it clones, so a run is refused in words while a prepare works.

**A run.** The runner (`cells/claude.rs`) takes a plan whose program is the wrapper and refuses any other. Then:
1. It clones the prepared cell behind the same wall (Adytum refuses another wall's), and refuses in words that name `xenonet cells prepare` when there is none. A run with no runs token is refused in words that name `xenonet runs sign-in`.
2. It stages the project (no `.env`, `.env.*`, `.envrc`, `.npmrc` or `.pypirc` at any depth; no `.git/config`, `.git/hooks` or `config.worktree`, and no `.git/modules` or `.git/worktrees`, whole, in the project's repository or any nested one; no link or special file; a name with a control or invisible formatting character such as a bidi control or a zero-width one is refused), writes a manifest of the staged files (path, size, SHA-256, hashed in blocks), and copies the project into `/tmp/xn-in/<folder>`. As root it first makes `/tmp/xn-in` (root-owned, 0755) and `/tmp/xn-in/<folder>` (the cell's user's), so the cell's user owns the project folder and not the one above it and can't swap it for a link.
3. As root it writes the run's settings and an empty MCP configuration into `/etc/xenonet-cell`, a folder the cell's user cannot write, so nothing in the project or the temp folder is loaded in their place. The settings are Claude Code's sandbox as the inner wall, built by the adapter's cell-only function: guest paths only, no hooks, no servers, `autoAllowBashIfSandboxed`, the vendor run's write denials from the guest folder (whether `.git` is a folder is taken from the staged copy), `Edit` and `Write` rules on the same paths, the sign-in variable denied to commands, WebSearch denied, and, for what Claude Code runs in its sandbox, no network but the run's domains (none). The cell itself reaches the public internet, which Claude Code needs for its API; it can't reach the host or private ranges.
4. It runs the wrapper as the cell's user under `env -i` with the plan's environment. Standard input is the token's line and then the prompt. The wrapper does `ulimit -c 0`, reads the line, makes it the body of a here-document that becomes descriptor 3 (a pipe under dash, and it stops unless that is a pipe: a shell that would use a temporary file fails closed), unsets the variable, sets the environment (git's guard, `CLAUDE_CONFIG_DIR` and `CLAUDE_CODE_TMPDIR` under the cell's home and temp, no auto-update, no nonessential traffic, `CLAUDE_CODE_OAUTH_TOKEN_FILE_DESCRIPTOR=3`), and replaces itself with Claude Code (`exec`, so no shell that read the token outlives the hand-over) with `--permission-mode acceptEdits`, the settings file, `--setting-sources=`, `--strict-mcp-config` with the empty configuration, `--disable-slash-commands` and `-p --output-format stream-json --verbose`. Nothing in a cell can answer a question, so what would ask is denied and listed.
5. Before copy-out, as root in the guest: it kills every process of the cell's user with `runuser -u cell -- kill -KILL -1` (the kernel signals them all at once, so a fork can't outrun it) until `pgrep -u cell` finds none, ten tries at most, and refuses the copy-out in words if any survive or a step errors; it refuses unless the folder is a directory owned by `cell` (a link is not followed) inside a root-owned `/tmp/xn-in`; it removes the folder's `.git`, refuses anything but plain files and folders with `find -P` that tests the folder itself, and makes the folder readable to the copier with `find -P … -exec chmod`, never a recursive chmod on a named path. It then copies into a fresh folder and walks it again on the host.
6. The cell is removed on success, failure and panic.

**The token.** It is the one `xenonet runs sign-in` keeps, in its own type (`RunsToken`: no `Clone`, a `Debug` that says nothing), joined to the prompt only inside the runner's exec. It is in no plan, record, log line, error, file copied in, argument or environment, and the options that carry it to the guest are held in a type whose `Debug` says nothing (Adytum's `ExecOpts` shows its stdin bytes, which can't be changed from here). The plain run path refuses the wrapper as a program, so only this run, which puts the token first, starts it.

**What is kept.** `<state folder>/cells/runs/<id>/`: `record.json` (prompt, state, last message, denials, files added, changed and removed against the manifest, the result folder), `output.jsonl` (the stream-json, cut at 1 MiB on a line) and `manifest.json`. It is outside every folder XenoNet tails or Claude Code reads. The store marks the run "confined: cell" before it begins. The session Claude Code named in the cell is marked when the run ends, since the id is the guest's to name, and only if it is `claude:` and a UUID that this machine has no session of; a mark the store won't keep turns the outcome to failed, in words that say the session must not be resumed, with the result kept. A resume, copy, wake or message of a marked one is refused in words. The result folder stays under Adytum's `xn-stage/` until it is discarded. The change is listed in the outcome by name and not applied until the person applies it.

**What comes back.** The record and result are the person's to look at and take in; every route and command below is `Who::You` (the window or the person's own terminal, never an agent), and the node's page code is in `src/cell-run.js`.
- `xenonet cells runs` lists the runs; `xenonet cells diff <run>` shows the change in full, computed in Rust (`cells/review.rs`) from the result against the manifest, with no git: a unified diff for text (the old text is read from the project while it still hashes as staged), "binary, N bytes" for the rest, added and removed files whole, and every name and line with control and invisible characters shown as `\x1b` or `\u{202e}`. The command shows it escaped again.
- `xenonet cells apply <run>` writes it into the project, all or nothing. It opens the project folder it was staged from (path, device and inode in the record, not a link), then reaches each destination from that folder's descriptor one name at a time with `openat` and `O_NOFOLLOW` (`cells/nofollow.rs`; one name per step is as strict as `openat2` with `RESOLVE_BENEATH | RESOLVE_NO_SYMLINKS`, and the same code runs on macOS and Linux). A folder on the way is refused when its device and inode are those of a config folder (`.git`, `.claude`, `.codex`, `.grok`, `.husky`, `.vscode`, `.devcontainer`, `.cursor`, `.gemini`, `.zed`, `.idea` or `.github/workflows`) beside it, at every depth and whatever its name: after each folder is opened, each config folder name is looked up in the folder it came from, and the same device and inode is refused. A destination file that is the same file as a config file in its folder (by device and inode) is refused too. A name with a letter that a case-insensitive volume folds into another (`ſ` for `s`, `ﬁ` for `fi`, `ß` for `ss`: any component whose Unicode compatibility form, lower-cased with `ß` as `ss`, differs from its plain lower case) is refused outright, not held, so those folds can't spell a config name past the name list. It refuses: a result that holds anything but plain files and folders; any path in `COPY_EXCLUDE`; a name with a control or invisible formatting character; a file the host has that the manifest doesn't (the run never saw it); a file whose hash differs from the manifest's (changed since staging, a removal of one included); and every config path, matched on the name as a case-insensitive volume folds it (`.git`, `.claude`, `CLAUDE.md`, `CLAUDE.local.md`, `AGENTS.md`, `.mcp.json`, `.codex`, `.grok`, `.husky`, `.vscode`, `.github/workflows`, `.gitmodules`, `.gitattributes`, `.envrc`, `.cargo/config*`, `.npmrc`, `.yarnrc.yml`, `.pre-commit-config.yaml`, `.devcontainer`, `.cursor`, `.gemini`, `.zed`, `.idea`, `GEMINI.md`, `.cursorrules`, `lefthook.yml`, `lefthook.yaml`, `mise.toml`, `.mise.toml`, `.tool-versions`, `.github/copilot-instructions.md`), at any depth and in any letter case. Config and left-out paths are held: they stay in the result folder for the person to copy by hand. Any refusal writes nothing; `--leave-held-out` writes the rest when only held paths were refused. Files are written to a temp file beside their destination, checked once more against the manifest, and renamed, mode 0644 or 0755 (0755 only when the result's file is executable).
- `xenonet cells discard <run>` removes the record and the result folder (only one under Adytum's `xn-stage/`). Runs older than seven days are removed when the service starts, when a run starts and when the list is read; the service has no other schedule.
- On the map the record is a session `claude:<run id>` in its project with `runsIn: "cell"` (xenonet-state `runtime/cell_runs.rs`; not an agent, and marked "confined: cell" under that id too). Its node says origin Cell and draws the run's state, last message, denials and files; Diff reads the change from the service, and Apply and Discard are marked yours, ask a second press, and are not pressed by the driver. Everything a cell made is set as text. The map is made again when a run starts, ends, is applied, discarded or swept, not only when the folder's file watch hears of it.

**Not in it yet:** Prepared cells are not compared with the registry's checked Claude Code. The flow has not run against a real cell: the live checks (the token unreadable from inside the sandbox, the host unreachable, a write outside the folder refused) wait for one.

Today every cell shares one Adytum home and one Lima SSH key, so a wall separates cells by name, ledger and network, not by key. Separate homes or keys per wall come before guests use the `cell` level.

Lima named networks join cells behind one wall over Lima's `user-v2` switch. UDP crosses within a wall's network, and nothing crosses between walls. Multicast doesn't cross, so the lab's mDNS checks still need `socket_vmnet`.
