# Keeping the integrations correct

XenoNet depends on things that change every week: harnesses, provider APIs, desktop apps, protocols, tools and libraries. Each one it integrates with has a folder, `integrations/<id>/`, that says which version XenoNet was verified with, which parts of it XenoNet depends on, and which files here use each part. One command reads them all.

```bash
npm run integrations -- list              # each one, the version verified and the newest
npm run integrations -- outdated          # what has a newer version
npm run integrations -- probe codex       # hold the real thing against the snapshots
npm run integrations -- bump codex        # take the newest version: probe it and record it
npm run integrations -- check             # offline: records, paths, snapshots and pins agree
```

`check` runs in `npm test`. `outdated` asks npm, PyPI, crates.io and GitHub, with no key, and says so when it can't reach one.

## What XenoNet is verified with

**Verified** is the version each was last checked at, the main one first; for prices and a web API with no version, it's the day they were read. **How** says what the check rests on: the real program was run, its published package or its docs were read, or a real sample taken earlier was used, with that version where it's another one. **Unverified** names what couldn't be checked. The record behind each name says how to check it, and has every version where a row says how many more.

The table is written from the records by `npm run integrations -- table`. `probe --write` and `bump` do that for you, and `check` fails when it's out of date.

<!-- supported: written by npm run integrations -- table -->

| Integration | Kind | Verified | How | Unverified |
|---|---|---|---|---|
| [a2a](../../integrations/a2a/integration.json) | protocol | a2aproject/A2A 1.0.1, a2a-lf 0.4.4, a2a-sdk 1.4.1, @a2a-js/sdk 1.3.0 | run, package read | The probe doesn't make contract/interop.json, since that needs XenoNet built; Agents on other stacks weren't run |
| [acp](../../integrations/acp/integration.json) | protocol | agent-client-protocol 5.10.0, @agentclientprotocol/sdk 2.16.0 | run, package read, real sample (ACP 1) | Grok Build and Hermes signed in to their own accounts; Copilot CLI and Gemini CLI past session/new through this client, which hands an agent no API key; Windows and macOS |
| [adytum](../../integrations/adytum/integration.json) | library | willctl/adytum 0ff5a51, lima-vm/lima (none), openai/codex 0.180.0 | run, package read | Anything in a real Lima cell |
| [anthropic-api](../../integrations/anthropic-api/integration.json) | provider | Claude API pricing 2026-12-23 | run (2.1.357), docs read | The prices of the retired Claude 3.5 and 3.7 models, which the page no longer lists; A session with CLAUDE_CODE_DISABLE_1M_CONTEXT set has a 200K window, and its transcript doesn't say so, so XenoNet shows 1M; Whether every platform that serves Claude charges the same; The credential proxy against Anthropic's API itself |
| [chatgpt-desktop](../../integrations/chatgpt-desktop/integration.json) | desktop | @openai/codex 0.180.0, ChatGPT desktop app 26.915.31945 | package read, docs read | The app itself; Where the app keeps its own codex; That ChatGPT Classic holds no Contents/Resources/codex, which is what keeps XenoNet from taking it for this app; The documentation of the links was read through a web search's summary, since developers.openai.com couldn't be reached from here |
| [claude-agent-sdk](../../integrations/claude-agent-sdk/integration.json) | library | @anthropic-ai/claude-agent-sdk 0.3.357 | run, package read | The body api.anthropic.com/api/oauth/usage answers with |
| [claude-code](../../integrations/claude-code/integration.json) | harness | @anthropic-ai/claude-code 2.1.357 | run, docs read | Whether the sandbox still holds commands to the limits written at 2.1.357; Whether a channel message reaches an idle session at 2.1.357; The elicitation, agent_needs_input and quota_auto_resume_stale notifications, which are taken from the docs, and what a session moved to the background leaves in its transcript; Anything on Windows or macOS, and a sign-in with a claude.ai account |
| [claude-desktop](../../integrations/claude-desktop/integration.json) | desktop | Claude desktop (none) | docs read, real sample (1.7196.0) | Claude desktop itself; claude://code/continue?session= and claude://resume?session=, which XenoNet opens sessions with; claude://code/needs-input, which isn't documented either; plan-usage-history.json; isStarred, worktreePath, branch and spawnedFrom in a session's record; Whether archiving in the desktop writes the archived.json beside the transcript that the Agent SDK reads, or only its own record |
| [cloud-assistants](../../integrations/cloud-assistants/integration.json) | tool | openai/tunnel-client 0.0.23 | package read, docs read | A real tunnel with a real dot, which needs an OpenAI organization; Claude and Gemini as remote actors |
| [cloudflared](../../integrations/cloudflared/integration.json) | tool | cloudflared 2026.12.2 | run | A tunnel that reaches Cloudflare's edge; A named tunnel whose credentials aren't in ~/.cloudflared; A tunnel made in Cloudflare's dashboard; cf-connecting-ip being set by the edge whatever the caller sent |
| [codex](../../integrations/codex/integration.json) | harness | @openai/codex 0.180.0 | run | A rollout Codex compressed itself; macOS and Windows; The settings of a cell signed in to ChatGPT; The legacy subagent tools, whose rollout items name several threads |
| [copilot-cli](../../integrations/copilot-cli/integration.json) | harness | @github/copilot 1.0.129 | run, package read | A session with GitHub's own models; The log's file size at which it is put aside by default; macOS and Windows; The &lt;id>.jsonl layout from before 1.0.11, kept from an older reading of the package |
| [cursor](../../integrations/cursor/integration.json) | harness | @cursor/sdk 1.7.0, Cursor desktop app 3.36.4 | run, package read, docs read | The desktop app itself; Windows paths as /c:/Users/... and an input that starts with a byte order mark; child_conversation_id in the desktop app's subagentStop; The values window_close and user_close of sessionEnd's reason, from the docs; cursor-agent, the terminal program; The Mac app's developer team and URL scheme |
| [electron](../../integrations/electron/integration.json) | library | electron 45.8.2, electron-builder 26.18.0, electron-updater 6.8.11 | run, package read | Installing and updating the packaged app on Windows and macOS; Whether macOS shows notifications from XenoNet's ad-hoc signed app; The Mac's Dock, login item and Applications folder calls, and Windows' toast activator and shortcut calls |
| [gemini-cli](../../integrations/gemini-cli/integration.json) | harness | @google/gemini-cli 0.74.1 | run | macOS and Windows; Signing in with Google, and what a real model's replies add to a record; The interactive terminal; The Notification hook never fired in these runs, so it and its fields are from the package's docs |
| [gh](../../integrations/gh/integration.json) | tool | cli/cli 2.108.0 | run | Windows' folder, %AppData%\GitHub CLI; Accounts kept in the system keyring |
| [git](../../integrations/git/integration.json) | tool | git/git v2.98.0 | run | What Git for Windows writes in a linked worktree's .git file and commondir |
| [github-actions](../../integrations/github-actions/integration.json) | tool | actions/checkout 7.0.1, and 4 more | package read | The workflows themselves run only on GitHub; GitHub's hosted images move by themselves |
| [google-api](../../integrations/google-api/integration.json) | provider | Gemini Developer API pricing 2026-12-23 | docs read | Google's pricing page itself, which couldn't be opened here; The days of the Flash models' prices, read through web search over Google's own pages |
| [grok-bot](../../integrations/grok-bot/integration.json) | desktop | grok-bot 0.68.1 | docs read (1.15.0), real sample | How 1.x runs a Bot's commands; The team id DCNK4UB866 in crates/xenonet-adapter/src/products.rs rests on that install alone |
| [grok-build](../../integrations/grok-build/integration.json) | harness | @xai-official/grok 1.0.116 | run | A signed-in session, which can run on Grok's daemon route; A terminal session's folder trust prompt; costUsdTicks in usage.json; macOS and Windows; The curl installer's file names in ~/.grok/downloads |
| [hermes](../../integrations/hermes/integration.json) | harness | NousResearch/hermes-agent 1.0.8, hermes-agent 0.19.0 | run, package read | The build stamp was not written in this run; Windows' folder, %LOCALAPPDATA%\hermes, comes from hermes_constants.py; A message handed to a session was seen in 1.0.8's `hermes chat -q`, and in 0.19.0's interactive CLI; A cron job that went well was seen in a run |
| [iroh-relay](../../integrations/iroh-relay/integration.json) | protocol | iroh-relay 1.7.0, iroh 1.7.0 | package read | A relay from 1.6.0 on offers relay protocol v3, which binds a client's handshake to the relay's URL, only when it knows its URLs |
| [jev](../../integrations/jev/integration.json) | tool | Arcobalneo/JevRouter b1cdf80 | run | The decision model itself |
| [mcp](../../integrations/mcp/integration.json) | protocol | modelcontextprotocol/modelcontextprotocol 2026-07-28, and 5 more | run, run (2.1.357), run (2025-11-25), package read | Windows; Copilot CLI and Hermes Agent; A remote server behind OAuth; The actor gateway's MCP over HTTP against the official clients |
| [muse](../../integrations/muse/integration.json) | desktop | muse 7.0 | docs read (4.0), real sample | The current version, and anything about the app since 7.0; The team id V9WTTPBFK9 in crates/xenonet-adapter/src/products.rs rests on that install alone |
| [ngrok](../../integrations/ngrok/integration.json) | tool | ngrok 3.39.16 | docs read | The agent itself; That `ngrok http` takes the log flags |
| [numbat](../../integrations/numbat/integration.json) | tool | perplexityai/numbat v0.3.0 | run, package read | The records of numbat's other agents |
| [openai](../../integrations/openai/integration.json) | provider | @openai/codex 0.180.0 | run, package read | What OpenAI's own servers answer; That a real access token still says when it ends, which is what makes Codex refresh it; Whether switching device code sign-in off in ChatGPT is what makes the code request a 404, and what the setting is called now; Which other limits OpenAI reports today, and whether a plan's own is always `codex` |
| [openai-api](../../integrations/openai-api/integration.json) | provider | OpenAI API pricing 2026-12-23, @openai/codex 0.180.0 | run, package read, docs read | OpenAI's pricing page itself, which couldn't be opened here; The day GPT-6.2 Astra and Sol came out; The priority-tier rates of the Codex models retired in 2026, which stand as they were on 2026-10-03, and of GPT-5.1 Codex mini and codex-mini, which have none, so a priority call to them has no price; The credential proxy against OpenAI's API itself |
| [opencode](../../integrations/opencode/integration.json) | harness | opencode-ai 1.19.6, @opencode-ai/plugin 1.19.6, @opencode/cli (none) | run | OpenCode 2; macOS and Windows; Which versions before 1.19.6 still work |
| [openrouter](../../integrations/openrouter/integration.json) | provider | @openrouter/sdk 1.5.285 | package read | A real decision and a real reading of a key, which need an OpenRouter key; That ~typesafe/jev-latest is still an alias OpenRouter answers |
| [openshell](../../integrations/openshell/integration.json) | tool | ai-openshell/openshell v0.1.14 | run, package read | A real gateway; OpenShell through WSL on Windows |
| [pi](../../integrations/pi/integration.json) | harness | @earendil-works/pi-coding-agent 1.11.0, djun/pi-harness 837bb20 | run, package read | A run export pi-harness itself saved; Pi inside an OpenShell sandbox |
| [rust-crates](../../integrations/rust-crates/integration.json) | library | iroh 1.7.0, and 33 more | run, package read | notify 9 on macOS and on Windows was compiled, not run; A machine on iroh 1.4 linking with one on 1.7; iroh-relay's relay_urls and min_protocol_version were set through its library, not through the program's config file |
| [rust-toolchain](../../integrations/rust-toolchain/integration.json) | tool | rust-lang/rust 1.100.1 | run | - |
| [spotify](../../integrations/spotify/integration.json) | provider | spotify-web-api 2026-12-23 | docs read | A real sign-in and player; Spotify's developer site was read through a search tool, not opened; Where the 429's QUOTA_EXCEEDED reason sits in the body, and what Retry-After says with it; The words and reasons of a 403 besides PREMIUM_REQUIRED, which come from other people's reports |
| [tailscale](../../integrations/tailscale/integration.json) | tool | tailscale.com 1.106.8 | run | Funnel reached from the internet; Tailscale's macOS and Windows apps, and the paths XenoNet looks for them at |
| [web-libs](../../integrations/web-libs/integration.json) | library | three 0.188.0, and 16 more | run, package read | - |
| [xai-api](../../integrations/xai-api/integration.json) | provider | xAI models and pricing 2026-12-23 | docs read | xAI's pages themselves, which couldn't be opened here, and whether a call of exactly 200,000 input tokens pays the higher rate, as the docs' wording has it; The day each model came out |

<!-- /supported -->

## Taking a new version

1. `npm run integrations -- bump <id>` installs the newest version in a temporary folder, reads what XenoNet depends on from it, prints what changed with the files that use it, and writes the new snapshots and version.
2. Run the tests it names. The tests in the adapter hold XenoNet's parsers and settings against the snapshots, so a change that matters fails one by name.
3. Fix what fails, and move the pin if it names one (`Cargo.toml`, `package.json` or `rust-toolchain.toml`).
4. Commit the record, its snapshots and the fix together.

### A version waits three days

When somebody takes over a package and publishes a bad version, it is mostly found and pulled within the first days. So a version counts as the newest only once it has been out for three days. `outdated` names a younger one as too new to take, not as behind, and `bump` takes the newest that is old enough, or nothing. Naming a version for `bump` doesn't get past this.

To take one sooner, such as a fix for a security hole, look at it first, then pass `--min-age 0` (or any number of days). `list`, `outdated`, `probe` and `bump` take it.

The day comes from the registry. A plain git tag or a branch has only the day its author wrote, so `bump` doesn't take one of those by itself: look at it, then name the version. GitHub's releases have a day, when GitHub answers. The wait covers the versions the records follow, not what those install in turn, nor what `cargo update` or `npm update` brings.

### Looking without writing

To look first and write nothing, use `probe <id> --version latest`. Without `--version`, a probe runs at the version already verified, so any difference means the snapshot or the probe is wrong, not the vendor.

An integration with no probe can't be read without signing in, or has no package. Check it as its record's `unverified` says, then record that you did: `npm run integrations -- bump <id> <version> --by-hand`.

If the newest version breaks something you won't fix now, put the reason in the upstream's `held`. It then shows as held, not behind.

## Every week

The Integrations workflow (`.github/workflows/integrations.yml`) runs `outdated` and every probe at the newest versions on Mondays, and whenever you start it by hand. It keeps one issue, "Integrations: what moved upstream": versions out for three days or more, what changed in the parts XenoNet depends on, and the code that uses them. It closes the issue when nothing is left, and leaves it closed if you closed it and nothing new has moved. It never changes code or opens a pull request. The job that runs downloaded programs can only read the repository, and a separate job writes the issue.

## What the doctor says

The version in a harness's record is the one the doctor compares with what's installed: "XenoNet's reader was last checked against Codex 0.180.0; 0.181.0 is installed". `node scripts/apps.mjs` copies it into `crates/xenonet-adapter/src/apps.json`, and `probe --write` and `bump` run that for you. A harness gets the row by naming its command in its adapter (`Platform::command`, and a `check::Release` among its `checks`). Gemini CLI has none: its `--version` takes seconds and leaves a temporary file in `~/.gemini` each time.

## A record

`integrations/<id>/integration.json` is an `integration/v1` (`crates/xenonet-model/src/integration.rs`):

| Field | What |
|---|---|
| `kind` | `harness`, `desktop`, `provider`, `protocol`, `tool` or `library` |
| `owner` | The files and folders here that own what is particular to it. Every adapter must be in one |
| `upstream` | What to follow for new versions, the main one first: `name`, `registry` (`npm`, `pypi`, `crates`, `github`, `git`, or `manual` with the `page` a person reads), `channel` (`latest`, an npm dist-tag, a git branch, or a line such as `5.x`), `verified` and the day it was `checked`. `repo` is the GitHub repository when the name isn't it |
| `surfaces` | The parts XenoNet depends on: the files that use each (`used`), `how` it was checked (`live`, `package`, `docs` or `recorded`), its `snapshot`, and the version it was `verified` at |
| `minimum` | The oldest version XenoNet supports, or null |
| `unverified` | What couldn't be checked, and how to check it. Never leave a guess out of this list |

A dependency's `verified` must be the version its lockfile has. An app in `src/shared/apps.js` that XenoNet does more than name has a record too, under its product's name (`openai/codex` is `integrations/codex`).

`integrations/<id>/contract/` holds the snapshots: event names, fields, flags and routes, sorted, with no times and nothing personal. Keep only what XenoNet depends on, tens of kilobytes at most.

## A probe

`integrations/<id>/probe.mjs` reads the contract from the real thing:

```js
export async function probe({ dir, versions, run }) {
  await run("npm", ["install", "--prefix", dir, `@openai/codex@${versions["@openai/codex"]}`]);
  const { stdout } = await run(`${dir}/node_modules/.bin/codex`, ["--help"], { clean: true });
  return { files: { "contract/commands.json": { commands: commandsIn(stdout) } }, notes: [] };
}
```

- `dir` is an empty folder that is deleted afterwards. `versions` has a version for each upstream, by name.
- `run(cmd, args, { env, cwd, home, timeout, clean, input })` runs a program and gives `{ code, stdout, stderr }`. Nothing it runs gets this environment's tokens or keys.
- Run a harness with `clean: true`. It gets a home of its own (`home`, or one inside `dir`), none of this environment but made-up Anthropic and OpenAI keys, and a network with only this computer in it. A home alone isn't enough: Claude Code can find your sign-in outside it. Where a turn needs a model, start a made-up API on `127.0.0.1` in the probe, and never keep the keys it's sent.
- Give the same answer every time: sort lists, and leave out times, ids and paths.
- A clean run needs Linux, WSL or a Mac. Windows can't close the network, so it refuses to run there. On Ubuntu 23.10 and later, as a regular user, set `kernel.apparmor_restrict_unprivileged_userns` to 0 first.

## Adding an integration

1. Write `integrations/<id>/integration.json`, and a `probe.mjs` if it can be read without signing in.
2. `npm run integrations -- probe <id> --write` makes the snapshots.
3. Add a test beside the code that uses each snapshot, which reads it and holds the parser or settings against it.
4. `npm run integrations -- table` puts it in the table above, and `npm run integrations -- check` says what's missing.
