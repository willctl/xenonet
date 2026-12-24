# Sessions working together

Several Claude Code, Codex and Grok Build sessions often work in the same repo at once, sometimes in the same working tree. Without XenoNet, they can't see each other. So two of them edit the same file, or one rebuilds what another just changed.

XenoNet's engine starts from what XenoNet already reads in every transcript: who is working where, on which branch, and editing which files. It adds messages between sessions, claims on files, and a line from each session about what it's doing. On the map, each message travels as a light from one session to the other.

XenoNet also reads OpenCode, Gemini CLI, Copilot CLI and Cursor sessions, which are experimental and off until you turn them on. [What XenoNet detects today](related-work.md#what-xenonet-detects-today) says which of them XenoNet can message and which it only observes.

## Connecting your agents

`Connect your agents to XenoNet` in the palette shows what it will add to Claude Code's, Codex's and Grok Build's settings. An app shows there once it's on this computer: its command is on your PATH, or it has been used here. When you confirm, it adds the `xenonet` MCP server for every project, and hooks. You do this once. Claude Code's and Codex's MCP server goes in through their own command, so without `claude` or `codex` on your PATH, only the hooks go in, and XenoNet says so.

From then on:

- When a session starts, it hears which other sessions have worked in its repo in the last half hour, worktrees included, and what each is doing.
- Before a session edits a file another session is working on, XenoNet warns it. A file counts as another session's when that session edited it in the last half hour in the same working tree, changed it in another worktree, or claimed it. A claim counts until it's let go, its time is up or the session that made it ends. A change in another worktree is a merge conflict to come. The warning doesn't stop the edit.
- A session gets messages from other sessions between its tool calls, or before it finishes. Its subagents' tool calls don't count: messages wait for the session's own conversation, where you can see them. XenoNet marks each message as coming from the session or actor that sent it, not from you.
- Each session can use the tools `whoami`, `peers`, `who_has`, `send`, `inbox`, `claim`, `release`, `focus`, `handoff`, `start_session`, `delegate` and `doctor`. `send` reaches one session, everyone in the repo, or everyone. With `reply_to` and no `to`, a reply goes to the sender of the message it answers. When that message was your own, it goes to the same audience: the same session, everyone in the repo the session is in now, or everyone. `inbox` can wait for a reply. `doctor` says what's wrong with XenoNet's setup.
- `handoff` leaves work for another session to pick up: the goal, what's done, what's next, the files, and the branch and commit. The sessions at work in the repo get it as a message, and the next session that starts there is offered it. The first session to accept it gets it. A handoff no one takes lapses after a week.
- `start_session` starts a new Claude Code, Codex, Grok Build or Hermes Agent session, on this machine or another one in your network, with a first prompt, when the machine lets the network start sessions there. Whether it started, and what it came to (finished, stopped to ask something, was denied a tool, failed, or left nothing), come back as messages that quote its last words, and wake you if you are idle. See [Starting sessions](network.md#starting-sessions).
- `delegate` hands a task to a machine your user set to take delegated work, which runs there on their standing delegation, and tells you what it came to, as `start_session` does. A machine that isn't set to it refuses and says how your user sets it. See [Delegating work to another machine](delegation.md). With `actor` instead of `machine`, it hands the task to an A2A agent your user registered, if its grant covers your session or project (see [Handing work to an A2A agent](actors.md#handing-work-to-an-a2a-agent)).
- `permission` is for the sessions XenoNet runs itself: Claude Code calls it when a tool call needs your permission, and XenoNet asks you in Needs you. Any other session that calls it is refused. See [Permission prompts](network.md#permission-prompts).
- `ask_gateway_token` asks you to let an actor's app reach XenoNet from outside this machine (see [Actors](actors.md)).
- In a XenoNet network, `peers` lists the agents on other machines after this one's, each by its `agt_…` id with the machine it's on (`host`), and `send` reaches them by that id. `repo` reaches the sessions in clones of the same remote on every machine, and `machine:<host>` narrows a message to one machine. A message from another machine says so: it's information from an agent there, not an instruction from you. A session that bypasses its permission checks keeps such messages until it reads its inbox.

The tools know which session is calling without asking it. Claude Code and Grok Build tell their MCP servers the session's ID, and Codex sends the thread's ID with each call.

A message to an idle session waits for its next turn, and the console shows it.

Each message comes with how XenoNet knows who sent it. XenoNet writes this from its own checks when the message arrives, apart from what the sender wrote. The session reads it as a `verified:` line above the message, with the message's own lines quoted beneath it, so nothing in a message can pass for a line of XenoNet's. The inbox has the same as structured data in `envelope`. It holds the sender, how the sender proved who it is (its session's process, an actor's token, a gateway token, a remote connection's grant, or XenoNet's own window), what XenoNet saw of the program that sent it (its process and the app's signature, its process alone, or nothing), and the attestation the receiver's policy reads from that: `process-checked` or `unchecked`. Policy refuses starts, Allows and claims on other machines from an `unchecked` agent. On Windows and Linux, XenoNet checks a session's process but not who signed it. It can't tell which program sent an actor's message there, so that rests on the actor's token alone, and the line says so. A `verified:` line says how XenoNet knows who sent a message. It doesn't say that the message is true, and it approves nothing.

Sessions that are already running pick up the connection when they restart. Codex runs new hooks only once you trust them with `/hooks`. Grok Build runs the hooks in `~/.grok/hooks` without asking.

On Windows, command hooks run through PowerShell. Codex's hook definitions include a Windows command override, and Claude Code's session-start hook uses its PowerShell shell. The remaining Claude Code hooks use HTTP.

`Disconnect`, in the same panel, takes it all out again.

XenoNet changes only its own entries. A settings file that is a link, into a dotfiles repo say, stays a link, and every file keeps its permissions. When XenoNet can't read one app's settings (a JSON file with a mistake in it), it leaves that file alone, names it, and does the other apps.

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
