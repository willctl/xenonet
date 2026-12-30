# Sessions working together

Before changing a file, ask your agent to check who else is editing it.
For example, in a repository with two active sessions, try this request.

> Check who is working on `src/alerts.js`. If another session has claimed it, ask what they're changing before you edit.

## Connecting your agents

Run `xenonet connect` or choose `Connect your agents to XenoNet` in the
palette. Review the settings for Claude Code, Codex or Grok Build and
confirm the changes. Restart the sessions and run `xenonet doctor`.

The setup adds hooks and the `xenonet` MCP server across projects.
For Claude Code and Codex, setup needs `claude` or `codex` on your `PATH` to
register the server. If setup added only hooks, make the command available
and run `xenonet connect` again.

[Check which other apps XenoNet can read or message](related-work.md#what-xenonet-detects-today).

Codex waits for you to trust new hooks in `/hooks`. Grok Build runs hooks in
`~/.grok/hooks` without a prompt. On Windows, Codex command hooks and the
Claude Code startup hook use PowerShell. Other Claude Code hooks use HTTP.

Use Disconnect in the same panel to remove XenoNet's entries. Setup preserves
permissions and symbolic links. If an app's settings file is unreadable,
XenoNet names the file, leaves it alone and continues with the other apps.

### What connected sessions can do

At startup, a session sees work from the past half hour in the repository,
including other worktrees. Claude Code and Grok Build supply a session ID.
Codex supplies a thread ID with each call.

| Task | Tools |
| --- | --- |
| Identify this session and its peers | `whoami`, `peers` |
| Check a file, claim it and let it go | `who_has`, `claim`, `release` |
| Describe the current task | `focus` |
| Send a message or wait for a reply | `send`, `inbox` |
| Leave work for another session | `handoff` |
| Check the connection | `doctor` |

### When an edit triggers a warning

A session gets a warning before it edits a file that another session has
claimed, changed in a different worktree or edited in the same working tree
in the past 30 minutes. The edit can continue. A claim ends when the session
releases it, the claim expires or the session ends.

The [red arc on the map](console.md#compare-edits) uses a shorter window.
It appears after two sessions edit the same file within ten minutes.

### Messages and replies

By default, a session receives messages between its own tool calls or before
the turn ends. A subagent's tool calls don't trigger delivery to the parent.
Idle sessions usually see messages on their next turn.
[Live delivery](live-delivery.md) can reach some idle sessions sooner.

Use `send` to contact a session, a repository or everyone. With `reply_to`
and no `to`, a reply goes to the original sender. Replying to your own
message repeats the audience. For a repository, that means the current repo.

On a [network](network.md), `peers` lists local sessions first. Use the
`agt_` ID for one recipient, `repo` for all clones of the same remote or
`machine:<host>` for one machine. Sessions running with permission checks
bypassed must read their inbox for messages from other machines.

<details>
<summary>How to read the sender information</summary>

The `verified:` line above a message describes how XenoNet identified the
sender. The quoted text below it comes from the sender. It carries no user
approval. The inbox exposes the same checks in `envelope`.

Identity evidence can come from the session process, an actor or gateway
token, a remote grant or XenoNet's own window. The envelope records whether
XenoNet checked a process or signature. An `unchecked` agent cannot start
sessions, approve requests or claim files on another machine.

Windows and Linux check the session process without checking its signature.
An actor's token identifies the actor there, but the sending program is unknown.

</details>

### Hand off or start work

A `handoff` records the goal, progress, next steps, files, branch and commit.
Active sessions in the repository receive a message. A new session sees the
offer at startup. The first session to accept takes the work. Unclaimed
handoffs expire after a week.

- [Start a session](network.md#starting-sessions) with `start_session` and
  an initial prompt on a machine that allows it. The session can run Claude
  Code, Codex, Grok Build or Hermes Agent.
- [Delegate to a machine](delegation.md) with `delegate` if its owner has
  enabled delegated work. Use `actor` in place of `machine` for a registered
  [A2A agent](actors.md#handing-work-to-an-a2a-agent) with a matching grant.

Both tools return updates by message, including failures and requests for input.
These updates can wake an idle session.

<details>
<summary>Requests that need your approval</summary>

Claude Code sessions that XenoNet starts can call `permission` to place a
[tool request](network.md#permission-prompts) in Needs you. XenoNet refuses
that call from other sessions. An `ask_gateway_token` request asks you to
let an [actor's app](actors.md) connect from outside this machine.

</details>

## Grok Build

Grok Build reads a hook's answer only at some events, so a Grok Build session hears XenoNet at other moments:

- It doesn't hear who else works in its repo when it starts, since Grok ignores what a hook says then. The `peers` tool says.
- An edit warning arrives with the edit's result, after the edit.
- Messages arrive with tool results and at the end of a turn. Grok drops what a hook says when you send a prompt, and as its session closes, so messages wait for the session's next turn then.

Grok Build records each turn's tokens in the session's `usage.json`, and what they cost only when you sign in with an API key. XenoNet counts them a turn at a time, as each turn ends. With a SuperGrok or X Premium sign-in, Token use, the session's stats and `xenonet spend` show Grok Build's cost as unknown, never as $0.

XenoNet writes its MCP servers into `~/.grok/config.toml` itself, as `[mcp_servers.xenonet]` tables, and leaves the rest of the file as it was, comments included. Its hooks go in a file of their own, `~/.grok/hooks/xenonet.json`. `GROK_HOME` moves both. [Grok Build in XenoNet](../design/grok-build.md) has the details.

## T3 Code

T3 Code runs Claude Code through the Agent SDK with your own Claude Code settings, so `xenonet connect claude` is all it needs: XenoNet's hooks fire and its MCP server connects in T3 Code's threads like in any other session. A thread's session shows on the map with T3 Code as its origin in the inspector, and the thread's title as its name.

A thread started in a worktree runs in a folder under `~/.t3/worktrees`. XenoNet puts its session in the project that worktree belongs to, with the worktree as the session's worktree, as it does for any [linked worktree](projects.md#worktrees).

What to know:

- T3 Code's threads default to full access with no operating-system sandbox. XenoNet's [confined starts](sandbox.md) cover sessions XenoNet starts, not threads started in T3 Code.
- Under T3 Code the hooks' environment has `T3CODE_THREAD_ID`, the thread's id. XenoNet doesn't use it yet.
- XenoNet reads T3 Code's Claude Code sessions only. It doesn't read T3 Code's own database. Codex under T3 Code is unchecked: Codex threads in a T3 Code worktree are placed by the same worktree rule, but nothing else about them has been tried.

## From a terminal

`xenonet connect` and `xenonet disconnect` do the same as the panel. `xenonet agents`, `xenonet who <path>` and `xenonet messages` show what the engine sees. [The xenonet command](cli.md) lists them all.

## As a Claude Code plugin

Claude Code can get the same MCP server and hooks from XenoNet's plugin instead. Install XenoNet first. The plugin runs the `xenonet` command from your PATH and can't install it. Then, in Claude Code:

```text
/plugin marketplace add willctl/xenonet
/plugin install xenonet@xenonet
```

The plugin adds:

- The `xenonet` MCP server, which runs `xenonet mcp`. In a session, its tools are named `mcp__plugin_xenonet_xenonet__peers` and so on, rather than `mcp__xenonet__peers`.
- The hooks that connecting adds, for the same events. `SessionStart` runs `xenonet hook claude`, and the others post to `http://127.0.0.1:47840/api/hook/claude`.
- A skill, `xenonet:coordinate`, that tells the session how to use the tools alongside other sessions.

The plugin reaches the installed XenoNet on port 47840. XenoNet Dev connects with entries of its own. Codex has no plugin, so connect it from the palette or with `xenonet connect codex`. On Windows, where the `xenonet` command is a `.cmd` script, connect Claude Code from the palette or with `xenonet connect` instead.

XenoNet keeps one copy of each hook, whichever way you connected first:

- While the plugin is installed and turned on, connecting Claude Code adds nothing to its settings. If connect's own entries are there from before, it shows them as to take out, and takes them out when you confirm.
- While connect's own hook for an event is in Claude Code's settings, XenoNet ignores the plugin's copy of it, so each event arrives once.
- `xenonet doctor` warns when both are there. Until connect's entries come out, sessions see XenoNet's tools twice.

`xenonet disconnect` takes out only connect's own entries. `/plugin uninstall xenonet@xenonet` in Claude Code removes the plugin. Uninstalling XenoNet doesn't remove it.

## Optional Claude Code hooks

XenoNet already catches questions and plan approvals by reading transcripts. Claude Code's hooks also tell it about permission prompts and notifications, which transcripts don't record. [Connecting your agents](#connecting-your-agents) adds these hooks, along with the engine's own.

To add them by hand instead, merge this block into the `hooks` of `~/.claude/settings.json` (47840 is the installed XenoNet's port):

```json
{
  "hooks": {
    "SessionStart": [{ "hooks": [{ "type": "command", "command": "xenonet hook claude --port=47840", "timeout": 10 }] }],
    "UserPromptSubmit": [{ "hooks": [{ "type": "http", "url": "http://127.0.0.1:47840/api/hook/claude", "timeout": 2 }] }],
    "Stop": [{ "hooks": [{ "type": "http", "url": "http://127.0.0.1:47840/api/hook/claude", "timeout": 2 }] }],
    "SessionEnd": [{ "hooks": [{ "type": "http", "url": "http://127.0.0.1:47840/api/hook/claude", "timeout": 2 }] }],
    "Notification": [{ "matcher": "permission_prompt|elicitation_dialog|elicitation_url_dialog|agent_needs_input|quota_auto_resume_stale", "hooks": [{ "type": "http", "url": "http://127.0.0.1:47840/api/hook/claude", "timeout": 2 }] }]
  }
}
```
