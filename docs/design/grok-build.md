# Grok Build in XenoNet

Grok Build is SpaceXAI's coding agent for the terminal, the `grok` command
(open source, Apache-2.0, [xai-org/grok-build](https://github.com/xai-org/grok-build)).
XenoNet treats its sessions as it treats Claude Code's and Codex's. They're
on the map, in the live tailer, in stats, search and the doctor, and they can
see and message the other sessions once you connect Grok Build.

This note says what Grok Build keeps, how XenoNet reads it, what XenoNet
writes into Grok Build's settings, how XenoNet starts Grok Build sessions,
and what's still to do. It's checked against Grok Build 1.0.116 as npm has
it (`@xai-official/grok`), run without signing in against a made-up model,
and the user guide it writes to `~/.grok/docs/user-guide/`.
[`integrations/grok-build`](../../integrations/grok-build/integration.json)
records what XenoNet depends on and which version each part was checked
with, and `npm run integrations -- probe grok-build --version latest` asks
the current version again. The adapter's tests read files that version wrote
(`adapters/grok-build/tests/fixtures/`).

## Where it sits

Grok Build is an app in the registry (`src/shared/apps.js`, schema
`app/v1`), with the id `grok`, like Claude Code's and Codex's entries, and
its adapter is `adapters/grok-build` ([vendor-layer.md](vendor-layer.md)):

- `roots`: `GROK_HOME`, else `~/.grok`.
- `context`: a 256,000-token window, until its usage updates say the size.
- `team`: the Apple team that signs the `grok` binary.
- `has`: `lines` (its updates go through the shared event stream),
  `sessions`, `connect`, `delivery`, `processes` and `caller`.
- `acp`: `grok agent --no-leader stdio`, how XenoNet starts one of its
  sessions as an ACP agent (below).

## What Grok Build keeps

Everything lives under `~/.grok`, or the folder `GROK_HOME` names.

| Path | What |
| --- | --- |
| `sessions/<group>/<session id>/` | One folder per session. The group is the working directory, URL-encoded. When that's over 255 bytes, the group is a slug and a hash, with the folder in a `.cwd` file inside it. |
| `…/summary.json` | The session's index entry: `info` (its id and folder), `generated_title`, `title_is_manual`, `session_summary`, `created_at`, `updated_at`, `last_active_at`, `current_model_id`, `parent_session_id`, `session_kind`, `hidden`, `source_workspace_dir`, `head_branch` and more |
| `…/updates.jsonl` | The conversation, one ACP session update a line, each in an envelope: `{ timestamp, method, params: { sessionId, update } }`, with the time in Unix seconds |
| `…/subagents/<subagent id>/meta.json` | A subagent the session ran, in snake case: `subagent_id`, `parent_session_id`, `child_session_id` (the subagent's own session, in the sessions folder like any other), `subagent_type`, `description`, `prompt`, `status`, `started_at` and more. Grok's cloud copy, `subagent.json`, has the same in camel case. |
| `…/signals.json` | Counts of the session's own, written as each turn ends. XenoNet reads one, the model's context window (`contextWindowTokens`). |
| `…/usage.json` | The session's tokens and cost, written as each turn ends: `{ sessionId, updatedAt, session, turns: [{ turnNumber, endedAt, turnId, …usage }] }`, each usage with `inputTokens`, `outputTokens`, `cachedReadTokens`, `cacheCreationTokens`, `reasoningTokens`, `modelCalls`, `costUsdTicks` and the same by model (`modelUsage`) |
| `hooks/*.json` | Your own hooks, which Grok runs without asking about them, in the folders you trust |
| `trusted_folders.toml` | The folders you trust (`/hooks-trust`) |
| `config.toml` | Settings and MCP servers (`[mcp_servers.<name>]`) |
| `auth.json` | Grok's sign-in, tokens included |
| `disabled-hooks` | Hooks you turned off in `/hooks` |
| `bin/`, `downloads/` | The `grok` command its installer puts there, and the binaries it links to. A global npm install puts `grok-<version>` in `bin/` and runs its own copy, `grok-native`, in the package. |

## Reading it

### Sessions

`adapters/grok-build/src/reader/listing.rs` lists the session folders,
and the watcher (`adapters/grok-build/src/watch.rs`) says when one
changes. `grok sessions list` prints one folder's sessions, for people.
Its ACP agent can list them too (`session/list`), but that means running
one, and the list names no parent, model or branch.

- A session is `grok:<session id>`, the id in `summary.json`'s `info`, or
  else its folder's name.
- Its title is `generated_title`, else the first line of `session_summary`,
  else "(untitled session)".
- Its folder is `info.cwd`, else its group decoded, else the group's
  `.cwd`. A session in one of Grok's worktrees (`source_workspace_dir`)
  belongs to the folder its work came from.
- A session whose `session_kind` starts with `subagent` is a subagent. Its
  own summary doesn't say whose (1.0.116 writes no `parent_session_id`
  there; one that has it is read too). The parent's
  `subagents/*/meta.json` does, naming it as its `child_session_id`,
  which Grok can write before the subagent's own summary. The meta.json
  gives its type (`subagent_type`, the session's `agentKind`), which the
  session's panel shows beside where it came from ("Grok Build subagent ·
  explore", with its parent linked), and what it was asked to do, its
  title until its summary has one. One with a parent and another kind is
  a fork.
- A session Grok marks `hidden`, or a `headless` one, is background work,
  as `codex exec` runs are.
- A folder with `updates.jsonl` and no `summary.json` yet is a session being
  made. It shows untitled, at the time its updates were written.

Both files, and `usage.json` and `meta.json`, go through lenient schemas
(`spacexai/grok-build/session-summary`, `spacexai/grok-build/update-line`,
`spacexai/grok-build/usage` and `spacexai/grok-build/subagent-meta`, under
`schemas/vendor/spacexai/grok-build/`), so a change in Grok's formats
shows as drift instead of quietly emptying the map.

### The conversation and live activity

`GrokLine` (`crates/xenonet-sources/src/lines.rs`) reads a line of
`updates.jsonl`, and the `grok` mapper (`line_events.rs`) turns it into
the events the tailer, stats and search read for every app.

| ACP update | Events |
| --- | --- |
| `user_message_chunk` | A prompt. A run of chunks is one prompt, all their text joined. |
| `agent_message_chunk` | The agent's message. A run of chunks is one message, all their text joined. |
| `agent_thought_chunk` | The agent's thinking, as Claude Code's is kept: shown folded in the session's transcript, and not indexed |
| `tool_call` | A tool call. Its name is the one Grok gives its own tools (`_meta`'s `x.ai/tool`), or an MCP tool's `server__tool` title written `mcp__server__tool`, or else ACP's kind. Its input names its file as `file_path`, from the call's locations when the input doesn't. A call to one of Grok's edit tools (the registry's `editTools`: `search_replace`, `write`, `edit`, `hashline_edit`, `apply_patch`) is an edit: one given `content` is a write, another an edit, so the map draws collisions with it and other sessions are warned about the file. |
| `tool_call_update` | How the call went, once it's completed or failed |
| `usage_update` | How full the context is, and its window. ACP has it, but no Grok Build tried (1.0.50, 1.0.77, 1.0.116) writes one. |
| Grok's own `_x.ai/session/update` lines | Nothing. The live tailer reads `turn_completed` itself (below). |

A run of chunks is one message with all its chunks' text, in the live
tailer, stats, search and the session's transcript. The mapper reads a
line at a time: a run's first chunk makes the message's events, and each
chunk after it says what it adds and the message's text so far, which
each reader puts in place of what it kept. A tool call, one of Grok's own
updates (a turn's end is one), or a chunk of another kind or prompt ends
the run; the context's fill doesn't. [blocks.md](blocks.md#grok-build-updates)
has what each reader does with it. The activity feed names a message once,
as it begins, by its first chunk's text.

A turn ends at the first of its hooks (`Stop`, `StopCancelled` or
`StopFailure`) and its `turn_completed` line, which the live tailer reads
for a session with no hooks, such as a subagent's. A turn whose process
died writes neither: a session XenoNet hasn't heard a hook from in the last
hour ends it after a minute with no new line and no tool call open.

How full the context is comes with each update
(`params._meta.totalTokens`), and the window from `signals.json`, from the
first turn's end. Until then the window is the registry's.

### Tokens and cost

The updates say how full the context is, not what a call took. Grok keeps that in the session's `usage.json`, which it writes as
each turn ends, before the update that ends the turn
(`session/usage_file.rs` in its source). XenoNet reads it with
`usage_turns` (`adapters/grok-build/src/reader/usage.rs`), through
its lenient schema (`spacexai/grok-build/usage`), and counts it as it
counts Claude Code's calls:

- A turn is a call on each model it used (`modelUsage`, else the turn's
  own figures on `primaryModelId`), at the time it ended (`endedAt`), with
  its model calls (`modelCalls`). A turn with no end time is left out, as
  a line with no time is.
- `inputTokens` is the whole prompt. Grok's ledger sums the API's
  `prompt_tokens`, which hold the cache reads, and adds cache reads and
  writes into it for a model on Anthropic's API. So XenoNet's input is
  `inputTokens` less `cachedReadTokens` and `cacheCreationTokens`, with
  those two apart. The output is `outputTokens`, reasoning included, as
  the Responses API counts it; `reasoningTokens` isn't added again.
- The cost is `costUsdTicks / 1e10` dollars, as Grok recorded it. XenoNet
  has no xAI prices and doesn't guess one. Grok records a cost only when a
  call says it, which an API key's calls do and a SuperGrok or X Premium
  sign-in's often don't. With none, or with only some (`costIsPartial`),
  the cost isn't known: it's null, never 0, wherever XenoNet shows a cost.
- The session totals (`session`) include history a session took over, so
  XenoNet counts turns, not totals. A fork, and a session resumed into a
  new one, starts with a copy of its parent's ledger, so in a session that
  came from another (`parent_session_id`), the turns that ended before it
  was made (`forked_at`, else `created_at`) are the parent's and aren't
  counted again.
- Grok adds a subagent's usage into the turn of its parent's that ran it,
  and the subagent's own session writes its own ledger too. A session whose
  `session_kind` starts with `subagent` is one, parent named or not. So the live
  tailer, Token use and `xenonet spend` count a subagent's tokens once,
  through its parent, and the subagent's own stats show its own turns.

The live tailer reads `usage.json` again after each of the session's lines
when it was written since (its size and time), and counts what each turn
adds: Grok folds a message you send during a turn into that turn, which
writes it again with more. Token use's line for Grok Build, the session's
tokens and the day's tokens come from it. Today's cost for Grok Build is
what Grok recorded; when none of its calls today has a cost, it's null
(`costs.byApp.grok`), and so is the day's (`costs.today`) when no call of
any app has a price. The model has no price either way, so it's named
under "not counted". `xenonet spend` shows it as unknown.

A session's stats put each turn's calls among its lines'
events, when the turn ended. Their cost isn't split by kind of token, so
the kinds' costs are null; a turn whose calls have no cost has a null
cost; and the context's fill comes from the usage updates, so today it has
none.

## What XenoNet writes

Connecting Grok Build (`xenonet connect grok`, or `Connect your agents to
XenoNet` in the palette) writes two things, both under `GROK_HOME`.
Connecting every app leaves Grok Build out until it's installed, which
XenoNet tells by the `grok` command or its folder.

- `[mcp_servers.xenonet]`, with its `env` table, in `config.toml`, and
  `xenonet-console` beside it for the installed XenoNet. `grok mcp add`
  rewrites the whole file and drops your comments, so XenoNet edits the
  text itself (`adapters/grok-build/src/connect/toml.rs`). It takes out its own
  tables and adds them at the end. Every other line stays as it was, it
  keeps the file's mode, and it saves a copy as
  `config.toml.before-xenonet` the first time. A server of that name
  written another way is left alone, and the panel says so.
- `hooks/xenonet.json`, a file of XenoNet's own. Grok runs the hooks in
  `~/.grok/hooks` without asking about them, unlike Codex. But a session in
  a terminal runs none of your hooks until you trust its folder: Grok asks
  the first time, or run `/hooks-trust`. A headless run and an ACP agent
  run them in any folder. Every XenoNet on the
  machine shares the file, each with its own port. Disconnecting takes
  out its own entries, and the file goes with the last of them.

The hooks run `xenonet hook grok`, which posts the event to
`/api/hook/grok`. Grok's payload has camelCase keys (`sessionId`,
`toolName`, `toolInput`, `stopHookActive`), most of them again in Claude
Code's spelling (`session_id`, `tool_name`), with the event in Claude
Code's spelling in `hook_event_name`. Every event also says how the
session asks before it acts (`permissionMode`: `default`, `auto`,
`bypassPermissions` or `plan`; a run started with `acceptEdits` or
`dontAsk` says `default`). The live tailer keeps
the last one a session's own hooks said (a subagent's, with its
`subagentType`, isn't the session's), and the session's panel shows it as
its permissions, as it does Claude Code's (`permission_mode` in its
hooks). XenoNet answers in Claude Code's format, which Grok reads, but
Grok doesn't hear an answer at every event:

| Event | What Grok does with an answer | What XenoNet answers |
| --- | --- | --- |
| `SessionStart` | Ignores it | Nothing |
| `UserPromptSubmit` | Throws away `additionalContext` | Nothing, and the session's messages stay unread |
| `PreToolUse` (edits) | Gives `additionalContext` with the call's result | A warning when another session has a hand in the file |
| `PostToolUse`, `PostToolUseFailure` | Gives `additionalContext` with the result | The session's messages |
| `Stop` | Keeps the turn going with `decision: block` and the reason. It also fires once as the session closes (`reason` `channel_closed` or `shutdown`), and reads no answer to that one | The session's messages, when `reason` is `end_turn` and the stop hook didn't already run this turn. At the session's close, nothing, so its messages wait for its next turn |
| `StopCancelled`, `StopFailure`, `Notification`, `SessionEnd` | Nothing | Nothing. They tell the tailer when a turn ended or a permission prompt waits, and the engine when a session ended. |

So a Grok Build session doesn't hear who else works in its repo when it
starts. It finds them with the `peers` tool.

A subagent's hook events carry its own session's id, not its parent's, and
its type (`subagentType`). It hears `SubagentStop` in place of `Stop`, which
XenoNet doesn't connect. XenoNet answers one as it answers a Claude Code
subagent's, with edit warnings and no messages. `SubagentStart` comes from
the parent, under the parent's id.

Grok also runs Claude Code's hooks (`[compat.claude] hooks`, on unless you
turn it off), with its own payload. XenoNet's Claude Code routes pass over
an event with Grok's camelCase keys (`hookEventName`, or `sessionId`
without `session_id`), unchecked, so a Grok session is heard once, on its
own route (`hook_written_by` in `xenonet-adapter`'s apps).

### Which session is calling

Grok Build runs a session's MCP servers with `GROK_SESSION_ID` set, so the
xenonet MCP server knows its session (`crates/xenonet-mcp/src/xenonet.rs`).
A server Grok started for a session serves no actor.

Requests in a Grok Build session's name must come from a `grok` process,
or from under one, as Codex's must come from Codex
(`crates/xenonet-engine/src/verify.rs`). XenoNet tells Grok's processes
apart by their program (the adapter's `processes` rules): `grok`, npm's
`grok-native` and `grok-<version>`, the `grok-<os>-<arch>` binaries in
`~/.grok/downloads`, and what `~/.grok/bin` links, where the installer
also puts an `agent` command that only counts there, since Cursor's CLI is
called `agent` too.

### MCP servers

An MCP server's panel lists the Grok Build settings that name it: the
user's `config.toml`, and `.grok/config.toml` in the folder of each Grok
session that called it (the generic MCP adapter's `adapters/mcp-catalog/src/info.rs`).
XenoNet reads servers written as tables of their own
(`[mcp_servers.<name>]`, the form `grok mcp add` writes), with their
command, args, url, `enabled` and the names of their `env` keys, never
the values (`adapters/grok-build/src/connect/toml.rs`). Grok also
reads `.grok/config.toml` in the folders between the repo's root and the
session's; XenoNet reads only the session's own.

### Cloud assistants

The assistant protocol counts Grok Build as a source beside Claude Code
and Codex (`crates/xenonet-actors/src/assistant`), and its session ids are
`grok:<id>`. With no `~/.grok`, the source is ready with no sessions.

## Taking up a session for a turn

A message for a session whose process has gone can take it up for one turn
([live-delivery.md](../guide/live-delivery.md)): `grok -r <id>
--output-format streaming-messages-json --prompt-file <file>`. That format
is Claude Code's stream, a line of JSON for each event, so XenoNet reads the
session's id, its last words and whether it called `send` as it reads
Claude Code's. (`json` prints one object over many lines, when the run
ends.) What differs:

- A turn that failed says why in the result's `errors`, with no `result`.
- A headless run has nobody to ask, so the first tool that needs a yes
  cancels the turn. The tool is named in that call's result, not in
  `permission_denials`. XenoNet reports the turn as denied that tool.
- An MCP tool is `<server>__<tool>`, called by that name or through
  `use_tool`.
- `--permission-mode acceptEdits` and `dontAsk` are taken and change
  nothing in a headless run: an edit still cancels the turn. `auto` runs it.

## Starting a session

XenoNet starts Grok Build sessions over ACP, with the generic client in
`adapters/acp` and the registry's `acp` command, `grok agent --no-leader
stdio`: a process of its own for each session, never a leader shared with
your own sessions. A start (`xenonet start`, the `start_session` tool, a
start from another machine) is decided and limited like any other
([delegation.md](../guide/delegation.md)); then XenoNet runs the agent with
none of its credentials in the environment, opens a session in the folder
and sends the first prompt as a turn, framed as who asked rather than as
the user's words (`crates/xenonet-service/src/compose/runtime/acp.rs`). The session stays
open between turns, and a message routed to it is its next turn, after the
router's consent and wake checks. It closes after half an hour with no
turn, or as soon as its agent ends: a message then takes another way (a
resume), and a permission request it left waiting leaves Needs you.

The agent's permission requests become prompts XenoNet holds until they're
answered. An Allow picks the agent's allow-once option and nothing wider,
and needs what any Allow needs: the person's presence, an actor's allow
scope or the person's delegation. A Deny picks reject-once. XenoNet offers
the agent no file system or terminal of its own, so it works through its
own tools, under its own sandbox and prompts, and it never answers
`authenticate`: you sign in to Grok Build yourself.

## The doctor

`xenonet doctor` says whether Grok Build is installed (on PATH or in
`~/.grok/bin`), signed in (that `auth.json` is there, never what's in it,
or an API key in `XAI_API_KEY`), whether XenoNet can read its sessions
folder, whether its sessions are connected, and whether Grok runs XenoNet's
hooks. An organization's `allow_managed_hooks_only` (in
`/etc/grok/requirements.toml`, `/etc/grok/managed_config.toml` or
`~/.grok`'s copies), or XenoNet's hooks turned off in `/hooks`, stop them.
Grok Build is optional, so not having it is a note, and the checks that
need it skip.

## In the console

Grok Build's sessions have a color in every theme (`colors.grok`, `--grok`),
a toggle under Filters that shows once there are any, a place in the legend,
and a line in Token use while they use tokens. The demo has three made-up
Grok Build sessions, written as Grok keeps them, so they go through the real
readers: their replies come in a chunk a sentence after a thought, and
their ledgers record tokens and no cost, as on a SuperGrok sign-in.

No desktop app hosts Grok Build's sessions, so they have no "open in app",
and XenoNet shows the session instead. If one does, it fits in as an
`opener` in its adapter, the way Claude desktop fits beside Claude Code,
with its name in `APP_DESKTOP` in `src/theme.js`. Grok Bot,
SpaceXAI's always-on agent, stays an actor.

## Still to do

- Renaming a session, by its `summary.json`'s title.
- Questions waiting on you read from the updates, as they are from Claude
  Code's transcripts.
- The context's fill in a session's stats, from `params._meta.totalTokens`,
  as the live tailer reads it.

## Checking it against a real install

Once `grok` is signed in and has run a session or two, in a repo, with
XenoNet connected:

1. Run `xenonet doctor`. The Grok Build checks pass, or say what to fix.
2. Run `xenonet connect grok`, then
   `diff ~/.grok/config.toml.before-xenonet ~/.grok/config.toml`. Only
   XenoNet's tables are new, and `grok mcp list --json` lists them.
3. In a Grok session, run `/hooks`. XenoNet's hooks are listed and enabled.
4. Run `xenonet drift`. Anything under Grok Build's sources names the field
   that moved.
5. Ask the session to call XenoNet's `whoami`. It names `grok:<its id>`.
6. From another session, `send` the Grok session a message, then have the
   Grok session run a tool. The message arrives with the result, once.
