# Containment

What Anthropic recommends for running agents in sandboxes, held against what XenoNet and [Adytum](https://github.com/willctl/adytum) do today, and the gaps in order. The guidance is [Agent containment best practices: sandboxing](https://support.claude.com/en/articles/17316105-agent-containment-best-practices-sandboxing-private-beta), with [How we contain Claude](https://www.anthropic.com/engineering/how-we-contain-claude) and [Securely deploying AI agents](https://code.claude.com/docs/en/agent-sdk/secure-deployment), read on 2026-12-23. It is written for autonomous security work with the most capable models, which is a harder case than XenoNet's, so "not held" below isn't always a fault. It is always said.

Related: [confinement](confinement.md) (the design), [sandboxed starts](../guide/sandbox.md) (what each app's sandbox holds), [authorization](authorization.md) (who may start what).

**How this was read.** From XenoNet's code and tests as of 2026-12-23, and Adytum's `main` at `a8d5b19`. Nobody ran a VM for this page: what a live test covers is named as such, and whether it has run is in [confinement](confinement.md#a-run-in-a-cell). Where the Adytum column names a branch `ct/a-…`, that work landed in Adytum's `main` the next day ([its pull request 10](https://github.com/willctl/adytum/pull/10)), and XenoNet builds with it: read the row as it was before. None of it has run on a real cell yet.

**The words.** *Held*: enforced, and a test says so. *Partly*: enforced for some runs or some of the way. *Not held*. *N/A*: about something neither has.

## The three kinds of run

- **`off`**: the app's own settings, for the person's own start only. Nothing below holds it.
- **`vendor`**: the app's own sandbox on this machine (Claude Code's Seatbelt or bubblewrap, Codex's). It shares the host's kernel. Every start by anyone but the person runs so, and is *guarded*: held to more than the person's own.
- **`cell`**: one turn in a Lima VM of Adytum's with the app's sandbox inside, the person's own start only.

An interactive session the person opens themselves is none of these: XenoNet watches it and doesn't hold it.

## Isolation

| Recommended | XenoNet | Adytum |
| --- | --- | --- |
| A guest kernel for each agent, not the host's | **Partly.** A cell run has one (a VM cloned for the run, removed after). A vendor run doesn't, and an unattended run (an intent, a delegation, another machine's start) can only be a vendor run: a cell is refused to anyone but the person (`crates/xenonet-service/src/compose/runtime/starts.rs`, `NOT_HERE` in `cellruns.rs`) | **Held** for Lima, microsandbox and Firecracker cells. **Partly** for WSL (one VM for all distros) and gVisor containers. **Not held** for bubblewrap and runc, which `CellSpec::isolation` says (`model/isolation.rs`) |
| No bare Docker or runc, no privileged mode, added capabilities, devices or host networking | **Held** in what XenoNet starts: it runs no container | **Held.** `--cap-drop ALL`, `no-new-privileges`, a pids limit, no option for the rest (`container.rs`, `tests/container.rs`). A sealed container must run under gVisor (`runc_sealed`) |
| The VM's monitor jailed, with seccomp | **N/A**, it is Adytum's | **Held** for Firecracker (its jailer, a user of its own, `--no-api`). Lima's `vz` and microsandbox have no jail of Adytum's. `ct/a-harden` is on the rest of this list |
| The agent's file tools see only the guest | **Held** in a cell. **Partly** in a vendor run: commands by the sandbox, file tools by permission rules (`adapters/claude-code/src/sandbox.rs`). Codex's sandbox reads the whole disk, so only the person may start it so (`sandbox_enough`) | **Held** when sealed: no mounts, ports or named networks (`policy/`) |
| The loop outside the sandbox, only its tools inside | **Not held.** Claude Code and Codex are the loop, and run inside the cell or on the host around their own sandbox. XenoNet has no loop to move | **N/A** |
| Local MCP servers outside, and none that write to outside state | **Held** for vendor and cell runs. A vendor run has XenoNet's server alone (`--strict-mcp-config`), a cell none. XenoNet's server does let a guarded run message sessions and ask for starts, each decided by [grants](authorization.md) on the host. A run at `off` has whatever its app is set up with | **N/A** |

## Network

| Recommended | XenoNet | Adytum |
| --- | --- | --- |
| No internet unless allowed, refused outside the guest | **Partly.** Commands reach no domain by default, and only ones the person listed for anyone else's run (`xenonet runs domains`). The app's own sandbox enforces that, inside the machine. The cell itself reaches the whole public internet, so what gets out of the inner sandbox does too | **Partly.** Sealed cells: none, or for Lima an open internet, since Lima's own traffic needs it. Firecracker and microsandbox filter outside the guest; Lima and WSL inside it, where root in the guest could lift it. No allowlist but OpenShell's. `ct/a-egress` is on it |
| The host, its LAN and cloud metadata unreachable | **Partly.** A cell: Adytum's guard. A vendor run: no network but the domains, which can't be an address, a metadata name or this machine's name (`starts::domain`). A listed name that resolves to this machine or a metadata service is Claude Code's sandbox's to refuse, as its sandbox-runtime 0.0.84 reads (not run here); one that resolves to a private address is let through | **Partly.** `169.254.0.0/16` is dropped by the Lima, Firecracker and WSL guards. The Lima guard names IPv4 ranges only (`lima/guest.rs`). `ct/a-egress` |
| No route from the agent's commands to the model API | **Held** for commands, by the row above, unless the person lists that host: nothing refuses it | `ct/a-egress` refuses such an entry unless it is said outright |
| Model calls checked for what makes the API fetch (MCP connector, web search and fetch, images and documents by URL) | **Partly.** `WebSearch` is denied, and `WebFetch` too unless domains were given. Codex's web search is off. No request is looked at, so this holds the app, not a program that has the credential. `adapters/modelproxy` refuses such a request, and no run goes through it yet | **N/A** |
| Denials logged where the agent can't reach them | **Not held.** What Claude Code denied is in its own output, which XenoNet keeps, and a call that was refused shows among the run's signs as one that failed (`evidence.rs`). The refused connections themselves are in no log. `ct/a-egress` | **Not held.** Guards drop in silence |

## Credentials

| Recommended | XenoNet | Adytum |
| --- | --- | --- |
| The model credential not in the agent's environment or disk | **Partly.** A Claude Code run gets a token of its own on a descriptor, in no environment or file, denied to its commands, and revocable (`runs.rs`, `cells/claude.rs`). Codex's key is in Codex's own environment in a cell, and a ChatGPT session in a RAM disk masked from commands (`cells/codex.rs`). In each, the real credential is inside the sandbox's machine | **N/A.** A cell gets the variables its caller names |
| A proxy outside that adds the credential and passes only model calls | **Not held.** It is built and tested (`adapters/modelproxy`), and nothing uses it: wiring it in changes the security model, so [the steps left](confinement.md#left-and-for-will-to-decide) are the owner's to decide | **N/A** |
| Never mount or show `~/.aws`, `~/.ssh`, `.env` and the like | **Held** for the home folder in vendor runs of Claude Code (`denyRead`) and in cells. **Held since this page** for a guarded run's own folder: `.env`, `.env.*`, `.envrc`, `.npmrc`, `.pypirc`, one list with the cell's copy (`xenonet_adapter::secrets`), and git configs that hold a sign-in, of every repository under it (`gitsecrets.rs`). **Not held** for a secret in a file of another name, or one the repository has committed. The person's own vendor run reads its folder's | **Held** when sealed: no mount of the home folder, no ssh agent, no proxy variables |
| Short-lived credentials, rotated after a run that looks wrong | **Partly.** `xenonet runs sign-in forget`, and a Codex session is revoked at OpenAI. A setup token is long-lived | **N/A** |

## Setup apart from the run

| Recommended | XenoNet | Adytum |
| --- | --- | --- |
| Install with a network first, then run without one | **Partly.** `xenonet cells prepare` installs with no credential and no project, and a run is a copy. The run's VM keeps the internet, which the app needs for its API. A project's own dependencies have no setup step: a run that needs them fails, or has domains | The pieces are there (a clone, a sealed microVM). `ct/a-egress` |
| Pinned images and tools | **Partly.** The VM's image and Codex are pinned by digest. Claude Code is the current release from Anthropic's installer, its version recorded and its digest not (`cells/prepare.rs`) | **Held**, by digest (`pins.json`). `ct/a-versions` |
| The folder's own settings, hooks and servers not loaded | **Held.** `--setting-sources=`, `--strict-mcp-config`, `--disable-slash-commands`, and a refusal for a `.claude` that holds hooks (`hook_walk.rs`). Codex: `--ignore-user-config`, `--ignore-rules`. `xenonet cells check` tries it in the prepared cell (`cells/check.rs`); that hasn't run in a real VM yet | **N/A** |

## Limits and the off-switch

| Recommended | XenoNet | Adytum |
| --- | --- | --- |
| A hard turn limit for every agent | **Partly.** 200 steps until the person sets another number (`xenonet runs limits`). Claude Code and Grok Build are told it, and XenoNet counts what a run started here prints. A resumed Codex turn, a Codex run in a cell and a session over ACP have their time limit alone (`xenonet-engine/src/delivery/limits.rs`) | **N/A** |
| A time limit, final, enforced mid-command | **Held.** Thirty minutes until the person sets another, from the start. At it the run and all below it are ended, mid-command too (`runs.rs`, `xenonet-os`'s `tree.rs`), or the cell is stopped, and only the person's own message starts another turn of that session. A program that cut itself off from the run can outlive it on this machine | **Partly.** A deadline for each command, if the caller gives one. `ct/a-harden` |
| Refuse to start when a limit can't be read | **Held.** A setting that can't be read starts nothing (`limits.rs`, `tests/bounds.rs`) | `ct/a-harden` |
| Stop one agent without the rest, and know how to stop them all | **Held.** `xenonet runs stop <run>` ends one, and `xenonet runs stop --all` ends them all and pauses XenoNet, so nothing starts behind them (`compose/runtime/bounds.rs`) | **Held**: `adytum stop <cell>`, `adytum rm <cell>` |
| Memory, CPU and process limits | **Not held** for a vendor run. **Held** for a cell, by its VM | **Held** for VMs. **Partly** for containers. **Not held** for bubblewrap. `ct/a-harden` |

## Supervision and evidence

| Recommended | XenoNet | Adytum |
| --- | --- | --- |
| Scope said in the instructions as intent, and enforced too | **Held since this page.** The first prompt of a vendor or cell run says what holds it, then that this is the scope of the work, that it isn't to look for a way past it, and to stop if it needs more (`starts::scope`). The sandbox enforces it regardless | **N/A** |
| The transcript kept where the agent can't change it | **Partly.** A cell run's output is on the host, cut at 1 MiB, and the cell can't reach it. A vendor run's commands can't write its transcript or XenoNet's log. XenoNet keeps a hash of each run's output beside it and says when the output is no longer what it wrote (`evidence.rs`). The hash isn't signed, and the app's own transcript isn't hashed | **N/A** |
| Someone or something watching, able to stop it | **Partly.** Runs show live on the map, and a guarded run's commands are asked about and answered by the delegation's rules or the person. In a cell nothing can ask, so what isn't allowed is denied and listed | **N/A** |
| Signs of an attempt to get out looked for afterwards | **Partly.** What a run reached for past its walls is read from its calls and shown on its node, in `xenonet runs signs` and in `xenonet cells runs` (`xenonet-sources/src/refusals/signs.rs`). A script written first and run after, or an encoded command, isn't seen, and nothing is stopped on a sign | **Not held** |
| State-changing steps apart from read-only ones, and with a person | **Partly.** A delegation never answers a delete, a push or a request to leave the sandbox. A cell's changes wait for the person to apply the digest they read (`cells/review.rs`) | **N/A** |
| Nothing planted for later sessions | **Held** for guarded runs: agent instruction files, hooks and git's config can't be written, and are put back if they were (`instructions.rs`). **Partly** otherwise: project scripts are the run's to edit | **N/A** |

## Testing and cleaning up

| Recommended | XenoNet | Adytum |
| --- | --- | --- |
| Test the sandbox before relying on it, and after a change | **Partly.** `cells prepare` checks some of it (ptrace scope, Codex's `/proc`, a canary for a ChatGPT session), and a cell prepared by other code is refused (`Prepared::stale`). `xenonet cells check` tries the prepared cell from inside copies of it, and a run is refused when its last check found something open (`cells/check.rs`). It hasn't run in a real VM yet, the person runs it, and a run with no check begins and says so. A vendor sandbox on this machine isn't tried | **Partly.** Live tests, run by hand. `ct/a-verify` makes them a command |
| Nothing left after a run | **Partly.** A cell and its staged copy go on success, failure, panic and after a crash. A vendor run's temp folder goes when its process group ends, but a program that left the group outlives the run where the sandbox has no process namespace (macOS). On Linux Claude Code's sandbox ends its programs with the command | **Held.** The ledger records each step and `reconcile` finishes or undoes it |
| The host kept lean and patched | The person's own machine, so **not held** by design: XenoNet runs where the person works | `ct/a-harden` adds the doctor's rows |

## The gaps, by what they'd let a run do

1. **Use the real credential from outside the inner sandbox.** What gets out of Claude Code's or Codex's own sandbox in a cell finds the credential and an open internet. Smallest fix: the cell's network closed to all but the credential proxy, which is built and not wired in ([what is left](confinement.md#left-and-for-will-to-decide)). `ct/a-egress` for the network.
2. **Run unattended on the host's kernel.** Intents, delegations and other machines' starts are vendor runs. Smallest fix: let the `cell` level take them, which waits for walls with keys of their own ([confinement](confinement.md)). Nobody is on it, and it changes who may do what, so it is the owner's to decide.
3. **Go on without a step limit, up to its time**, where the app takes none: a resumed Codex turn, a Codex run in a cell, a session over ACP. The fix is to read a resumed Codex turn's events, and a cell's output as it comes. Nobody is on it.
4. **Reach a private address through a listed name that resolves there.** The app's sandbox makes the connection, so XenoNet can't check where a name leads at the time. Claude Code's refuses this machine's own addresses, link-local ones and the metadata services', and leaves private ranges open unless `network.deniedResolvedAddresses` names them (sandbox-runtime 0.0.84's source; Claude Code 2.1.357 has the same rule's text in it). Smallest fix: name them there, once an intranet host a person listed on purpose has a way through, or the credential proxy's sibling, an egress proxy of XenoNet's own. `ct/a-egress` has it for cells, nobody for vendor runs.
5. **Try to get out without a sign of it**, by a script or an encoded command. Its calls are read for signs now; what a program does inside one is not. The fix is the wall's own log of what it refused. `ct/a-egress` has it for cells.
6. **Leave a program running on macOS** after its run. The fix is a note of the run's descendants while it goes, which the runner doesn't take. A run that is stopped or reaches a limit has its descendants ended (`tree.rs`), but one that ends by itself doesn't.
7. **Depend on a wall that was never tried** on this machine: a vendor sandbox, or a cell whose person never ran `xenonet cells check`. Smallest fix: `prepare` runs the check itself. `ct/a-verify` has Adytum's part.
8. **Install a Claude Code nobody pinned** into a prepared cell. The fix is the pin and digest Codex already has in `cells/codex.rs`, for Claude Code. Nobody is on it.
9. **Read a secret with an unusual name** in its folder. No name list ends this. A cell or a clean checkout does.

Closed with this page:

- A guarded run could print its folder's `.env` and hand it to whoever asked, in its last words. Seen with Claude Code 2.1.357 and the settings as they were. Now denied to its commands and its file tools ([how](../guide/sandbox.md#claude-code)).
- The same with a token in a git config, which git must be able to read. Now the run is refused, in words that name the file.
- A list of domains could hold an address (`169.254.169.254`) or a metadata service's name. Now such an entry is refused, whoever gives it.
- A run was told what held it and not what it was meant to do. Now it is told both.

## The alignment check

- **Goal:** 3 (secure, under named authority), and 9 (say which property holds and how we know).
- **Actors and outcomes:** bots do work for others on the person's machines, and what they may read and reach decides whether that can be allowed at all.
- **One-of-anything:** none added. The rules are for each run and each folder.
- **Who, under what authority:** nothing new is allowed. Guarded runs lose a folder's secrets, no run's domains may be an address, and the rest is as it was.
- **Vendor knowledge:** the list of names is the adapter crate's, and how a sandbox is told is Claude Code's adapter's.
- **Properties:** `a_run_for_others_cannot_read_the_projects_secrets_and_a_persons_own_can`, `a_cells_copy_leaves_out_every_file_a_vendor_run_for_others_cannot_read`, `a_run_for_others_is_refused_where_gits_config_holds_a_sign_in_and_the_persons_own_is_not`, `no_run_is_let_reach_an_address_the_metadata_service_or_this_machine_by_name`, `a_sandboxed_run_is_told_so_in_its_first_prompt`.
