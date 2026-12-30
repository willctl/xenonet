# Containment

Compare the controls on a [sandboxed start](../guide/sandbox.md) with
those available in a [cell](confinement.md). [Authorization](authorization.md)
determines who can start the run. These controls limit what the run can do.

*Held* means the code enforces the control and has a test for it. *Partly*
means the control covers only some runs or actions. Check the limits for
your execution mode before granting access.

## The three kinds of run

- **`off`**: the app's own settings, for the person's own start only. Nothing below holds it.
- **`vendor`**: the app's own sandbox on this machine (Claude Code's Seatbelt or bubblewrap, Codex's). It shares the host's kernel. Every start by anyone but the person runs so, and is *guarded*: held to more than the person's own.
- **`cell`**: one turn in a Lima VM of Adytum's with the app's sandbox inside, the person's own start only.

An interactive session the person opens themselves is none of these: XenoNet watches it and doesn't hold it.

## Isolation

| Recommended | XenoNet |
| --- | --- |
| A guest kernel for each agent, not the host's | **Partly.** A cell run has one (a VM cloned for the run, removed after). A vendor run doesn't, and an unattended run (an intent, a delegation, another machine's start) can only be a vendor run: a cell is refused to anyone but the person (`crates/xenonet-service/src/compose/runtime/starts.rs`, `NOT_HERE` in `cellruns.rs`) |
| No bare Docker or runc, no privileged mode, added capabilities, devices or host networking | **Held** in what XenoNet starts: it runs no container |
| The VM's monitor jailed, with seccomp | **N/A**, it is Adytum's |
| The agent's file tools see only the guest | **Held** in a cell. **Partly** in a vendor run: commands by the sandbox, file tools by permission rules (`adapters/claude-code/src/sandbox.rs`). Codex's sandbox reads the whole disk, so only the person may start it so (`sandbox_enough`) |
| The loop outside the sandbox, only its tools inside | **Not held.** Claude Code and Codex are the loop, and run inside the cell or on the host around their own sandbox. XenoNet has no loop to move |
| Local MCP servers outside, and none that write to outside state | **Held** for vendor and cell runs. A vendor run has XenoNet's server alone (`--strict-mcp-config`), a cell none. XenoNet's server does let a guarded run message sessions and ask for starts, each decided by [grants](authorization.md) on the host. A run at `off` has whatever its app is set up with |

## Network

| Recommended | XenoNet |
| --- | --- |
| No internet unless allowed, refused outside the guest | **Partly.** Commands reach no domain by default, and only ones the person listed for anyone else's run (`xenonet runs domains`). The app's own sandbox enforces that, inside the machine. The cell itself reaches the whole public internet, so what gets out of the inner sandbox does too |
| The host, its LAN and cloud metadata unreachable | **Partly.** A cell: Adytum's guard. A vendor run: no network but the domains, which can't be an address, a metadata name or this machine's name (`starts::domain`). A listed name that resolves to this machine or a metadata service is Claude Code's sandbox's to refuse, as its sandbox-runtime 0.0.84 reads (not run here); one that resolves to a private address is let through |
| No route from the agent's commands to the model API | **Held** for commands, by the row above, unless the person lists that host: nothing refuses it |
| Model calls checked for what makes the API fetch (MCP connector, web search and fetch, images and documents by URL) | **Partly.** `WebSearch` is denied, and `WebFetch` too unless domains were given. Codex's web search is off. No request is looked at, so this holds the app, not a program that has the credential. `adapters/modelproxy` refuses such a request, and no run goes through it yet |
| Denials logged where the agent can't reach them | **Not held.** What Claude Code denied is in its own output, which XenoNet keeps, and a call that was refused shows among the run's signs as one that failed (`evidence.rs`). The refused connections themselves are in no log. the cell backend |

## Credentials

| Recommended | XenoNet |
| --- | --- |
| The model credential not in the agent's environment or disk | **Partly.** A Claude Code run gets a token of its own on a descriptor, in no environment or file, denied to its commands, and revocable (`runs.rs`, `cells/claude.rs`). Codex's key is in Codex's own environment in a cell, and a ChatGPT session in a RAM disk masked from commands (`cells/codex.rs`). In each, the real credential is inside the sandbox's machine |
| A proxy outside that adds the credential and passes only model calls | **Not held.** It is built and tested (`adapters/modelproxy`), and nothing uses it: wiring it in changes the security model, so [the steps left](confinement.md#the-proxy) are the owner's to decide |
| Never mount or show `~/.aws`, `~/.ssh`, `.env` and the like | **Held** for the home folder in vendor runs of Claude Code (`denyRead`) and in cells. **Held since this page** for a guarded run's own folder: `.env`, `.env.*`, `.envrc`, `.npmrc`, `.pypirc`, one list with the cell's copy (`xenonet_adapter::secrets`), and git configs that hold a sign-in, of every repository under it (`gitsecrets.rs`). **Not held** for a secret in a file of another name, or one the repository has committed. The person's own vendor run reads its folder's |
| Short-lived credentials, rotated after a run that looks wrong | **Partly.** `xenonet runs sign-in forget`, and a Codex session is revoked at OpenAI. A setup token is long-lived |

## Setup apart from the run

| Recommended | XenoNet |
| --- | --- |
| Install with a network first, then run without one | **Partly.** `xenonet cells prepare` installs with no credential and no project, and a run is a copy. The run's VM keeps the internet, which the app needs for its API. A project's own dependencies have no setup step: a run that needs them fails, or has domains |
| Pinned images and tools | **Partly.** The VM's image and Codex are pinned by digest. Claude Code is the current release from Anthropic's installer, its version recorded and its digest not (`cells/prepare.rs`) |
| The folder's own settings, hooks and servers not loaded | **Held.** `--setting-sources=`, `--strict-mcp-config`, `--disable-slash-commands`, and a refusal for a `.claude` that holds hooks (`hook_walk.rs`). Codex: `--ignore-user-config`, `--ignore-rules`. `xenonet cells check` tries it in the prepared cell (`cells/check.rs`); that hasn't run in a real VM yet |

## Limits and the off-switch

| Recommended | XenoNet |
| --- | --- |
| A hard turn limit for every agent | **Partly.** 200 steps until the person sets another number (`xenonet runs limits`). Claude Code and Grok Build are told it, and XenoNet counts what a run started here prints. A resumed Codex turn, a Codex run in a cell and a session over ACP have their time limit alone (`xenonet-engine/src/delivery/limits.rs`) |
| A time limit, final, enforced mid-command | **Held.** Thirty minutes until the person sets another, from the start. At it the run and all below it are ended, mid-command too (`runs.rs`, `xenolib-os`'s `tree.rs`), or the cell is stopped, and only the person's own message starts another turn of that session. A program that cut itself off from the run can outlive it on this machine |
| Refuse to start when a limit can't be read | **Held.** A setting that can't be read starts nothing (`limits.rs`, `tests/bounds.rs`) |
| Stop one agent without the rest, and know how to stop them all | **Held.** `xenonet runs stop <run>` ends one, and `xenonet runs stop --all` ends them all and pauses XenoNet, so nothing starts behind them (`compose/runtime/bounds.rs`) |
| Memory, CPU and process limits | **Not held** for a vendor run. **Held** for a cell, by its VM |

## Supervision and evidence

| Recommended | XenoNet |
| --- | --- |
| Scope said in the instructions as intent, and enforced too | **Held since this page.** The first prompt of a vendor or cell run says what holds it, then that this is the scope of the work, that it isn't to look for a way past it, and to stop if it needs more (`starts::scope`). The sandbox enforces it regardless |
| The transcript kept where the agent can't change it | **Partly.** A cell run's output is on the host, cut at 1 MiB, and the cell can't reach it. A vendor run's commands can't write its transcript or XenoNet's log. XenoNet keeps a hash of each run's output beside it and says when the output is no longer what it wrote (`evidence.rs`). The hash isn't signed, and the app's own transcript isn't hashed |
| Someone or something watching, able to stop it | **Partly.** Runs show live on the map, and a guarded run's commands are asked about and answered by the delegation's rules or the person. In a cell nothing can ask, so what isn't allowed is denied and listed |
| Signs of an attempt to get out looked for afterwards | **Partly.** What a run reached for past its walls is read from its calls and shown on its node, in `xenonet runs signs` and in `xenonet cells runs` (`xenonet-sources/src/refusals/signs.rs`). A script written first and run after, or an encoded command, isn't seen, and nothing is stopped on a sign |
| State-changing steps apart from read-only ones, and with a person | **Partly.** A delegation never answers a delete, a push or a request to leave the sandbox. A cell's changes wait for the person to apply the digest they read (`cells/review.rs`) |
| Nothing planted for later sessions | **Held** for guarded runs: agent instruction files, hooks and git's config can't be written, and are put back if they were (`instructions.rs`). **Partly** otherwise: project scripts are the run's to edit |

## Testing and cleaning up

| Recommended | XenoNet |
| --- | --- |
| Test the sandbox before relying on it, and after a change | **Partly.** `cells prepare` checks some of it (ptrace scope, Codex's `/proc`, a canary for a ChatGPT session), and a cell prepared by other code is refused (`Prepared::stale`). `xenonet cells check` tries the prepared cell from inside copies of it, and a run is refused when its last check found something open (`cells/check.rs`). It hasn't run in a real VM yet, the person runs it, and a run with no check begins and says so. A vendor sandbox on this machine isn't tried |
| Nothing left after a run | **Partly.** A cell and its staged copy go on success, failure, panic and after a crash. A vendor run's temp folder goes when its process group ends, but a program that left the group outlives the run where the sandbox has no process namespace (macOS). On Linux Claude Code's sandbox ends its programs with the command |
| The host kept lean and patched | The person's own machine, so **not held** by design: XenoNet runs where the person works |

## Limits to check before a run

- A program outside the inner sandbox may still reach a provider credential.
  The [model proxy](confinement.md#the-proxy) is separate from the run path.
- Allowing a hostname does not by itself restrict which addresses it can resolve to.
- Command logs describe calls. They cannot show every action inside a script.
- Check the prepared environment with `xenonet cells check`. A prepared
  cell alone does not establish that every restriction works on that host.
