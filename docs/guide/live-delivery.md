# Live delivery and scopes

A message from one session to another normally waits for the hooks: the
other session gets it during its current turn, or when it next starts one.
Live delivery puts it into the session as it's sent, even when the session
is idle. This page covers how, how to choose who gets a message, what actors
may see, and the guards that keep messages from being misused.

## How a message gets in

XenoNet tries these in order and uses the first that works:

| Way in | For | What it takes |
|---|---|---|
| Listening after a turn | Claude Code, including headless runs (`claude -p`) | Start the session with XenoNet's listen settings (below). |
| ACP | a Grok Build or Hermes Agent session XenoNet started and holds open | Allow the session. The message is its next turn, between its turns. XenoNet closes the session after half an hour with no turn. The next message opens a Hermes session again, for the last 20 it closed and until XenoNet restarts; a Grok Build one is resumed instead (below). |
| Claude Code channel | an idle Claude Code CLI session | Claude Code 2.1.80 or later, started with XenoNet as a channel (below). A working session gets the message from its hooks during its turn, which is sooner. |
| OpenCode's server | OpenCode TUI | Start OpenCode with `--hostname 127.0.0.1`, and allow the session: `xenonet live allow <session>`. |
| Typing into tmux | any harness in a tmux pane | Allow the session. The sender must be you, or an actor with a token. |
| Headless resume | a Claude Code, Codex or Grok Build session that has ended | Allow the session. XenoNet starts it again for one turn. |
| Hooks (next turn) | Claude Code, Codex, Grok Build | Nothing beyond connecting your agents. |

If nothing picks a message up within a minute, XenoNet notifies you. A
message pushed through a channel or typed into a pane that nothing
acknowledged also goes back to the hooks, so the session's next turn still
gets it. `xenonet live` shows each delivery's state: `live`, `next-turn` or
`notified`, and how long it took to be acknowledged. The sender's answer
says which way each message is going: "right away, through its channel",
or when the session next starts a turn.

A session gets each message once, whichever of its hooks, its inbox and
these ways comes first. It counts as seen, and its sender's machine is told
so, only when the answer that carries it was still wanted: a message found
by an inbox wait you stopped with Esc, or by a hook that had timed out,
stays unread for the session's next turn.

### Claude Code

```
xenonet doctor --live
```

prints the command to start Claude Code with XenoNet as a channel:

```
claude --dangerously-load-development-channels server:xenonet
```

Channels are a Claude Code research preview
([reference](https://code.claude.com/docs/en/channels-reference)), and
XenoNet's channel isn't on Anthropic's allowlist yet, so Claude Code asks
you to confirm each time the session starts. Team and Enterprise
organizations have to turn channels on first (`channelsEnabled`). XenoNet
only pushes to a session that was started this way, naming its own server
(`server:xenonet`, or `server:xenonet-dev` for XenoNet Dev). Any other
session gets messages through its hooks.

Claude Code asks MCP servers for protocol revision 2026-07-28 first, but
registers a channel only on the 2025 handshake, since the newer revision has
no way to carry a channel's messages. So XenoNet's MCP server answers a
session started as a channel on the 2025 handshake. If a message doesn't
arrive, start the session with `claude --debug` and look for "Channel
notifications" in the debug log, which says whether the channel was
registered and why not.

### Listening after a turn

A session started with XenoNet's listen settings waits at the end of each
turn, for up to five minutes, for a message. One that comes keeps it going,
as if it had arrived during the turn. `xenonet doctor --live` prints the
command:

```
claude --settings "$HOME/…/listen-47840.json"
```

The settings add one Stop hook, beside the hooks in your other settings,
and only to that session, so no other session waits on XenoNet at the end
of a turn. They also raise the number of times in a row that a hook may
carry a turn on (`CLAUDE_CODE_STOP_HOOK_BLOCK_CAP`): Claude Code stops at
eight, and would drop the ninth message. That holds for your own Stop hooks
in that session too. This works where channels don't: in headless runs (`claude -p`),
which can then take a reply before they exit. Each message it hands over
counts against the wake budget. A message that comes while the session
isn't listening, or that the budget holds back, waits for its next turn.
Interrupt a listening session as you would any turn (Esc, or Ctrl-C for a
headless run).

### Resuming a session that has ended

A Claude Code, Codex or Grok Build session whose terminal closed, or
whose headless run finished, has no process to take a message. If you
allow it (`xenonet live allow <session>`), or the machine's wake setting is
the network (below), XenoNet starts it again for one turn with the message
as its prompt: `claude -p --resume <id>`, `codex exec resume <id>` or
`grok -r <id>`. The turn goes into the same session, so you see it when you
next open it. XenoNet does this only while no process runs the session, one
turn at a time, in the session's own folder, with the message passed on
standard input; Grok Build reads it from a file only you can read, which
goes when the turn ends. A resumed Claude Code turn listens afterwards, as
above, so it can take an answer. Sessions that ended and can be resumed
stay among the ones you can message by name.

The interactive Codex runs its threads in a background server of its own,
which outlives the terminal. A Codex session counts as ended when that
server lets it go, about a minute after you quit. Until then a message
waits for its next turn, and `codex exec resume` would be refused. A
session you start with `codex --no-daemon` stays in its own terminal and
ends with it.

XenoNet looks for the program in this order:

- Claude Code: `claude` on your `PATH`, then where Claude Code's installer
  puts it (`~/.local/bin/claude`, or `claude.exe` there on Windows, where
  the installer leaves that folder off `PATH`), then the copy of Claude
  Code that Claude desktop keeps in its own folder
  (`claude-code/<version>/…`, the newest version whose build Claude
  desktop marked `.verified`), then the path in `XENONET_CLAUDE_BIN`.
- Codex: the path in `XENONET_CODEX_BIN`, then the `codex` the ChatGPT
  desktop app ships, then `codex` on your `PATH`.

On Windows, `PATH` is searched with each extension in `PATHEXT`, so an npm
install's `claude.cmd` is found. A `.cmd` or `.bat` runs through
`cmd.exe /d /s /c`, with cmd.exe taken from `%ComSpec%` (or
`%SystemRoot%\System32`), never looked for in the session's folder, and
each argument quoted once. XenoNet won't pass one an argument that
contains `"`, `%` or `!`, or ends in `\`, since cmd.exe would read them.
Each turn runs in a job object, so stopping it stops cmd.exe and
everything it started, and the turns under way stop when XenoNet's
service does.

Each resumed turn's output goes to `runs/<id>.log` in XenoNet's state
folder. A log keeps the first 1 MB, and past that the end of each turn: the
last 64 KB before the session said its turn was over, or before the run
ended. That is where a turn's last words and what it was denied are read, so
a long turn still ends with them. Logs older than a week are deleted. XenoNet's store records when each run started, its exit code and
how long it took, and what ended it if it didn't end by itself. At most 4
turns run at once on a machine, one per session. A message that comes while
4 are running waits for the session's next turn.

Nobody watches these turns, so each has a time limit and a step limit from
its start: 30 minutes and 200 steps (a step is one answer of the model)
until you say otherwise.

```
xenonet runs limits                          # what they are
xenonet runs limits set --minutes 60 --steps 400
xenonet runs list                            # what runs now
xenonet runs stop <run>                      # ends one, and no other
xenonet runs stop --all                      # ends them all, and pauses XenoNet
```

A turn that reaches a limit is ended where it is, even in the middle of a
command, and so is one you stop. That is for good: no session, actor or
machine can have XenoNet resume it after that, whatever you allowed them.
Only your own message starts another turn of it. New limits hold for turns
that start after you set them. If they can't be read, nothing starts until
you set them again.

`stop --all` is also in the window, as the command "Stop everything running
unattended". Nothing starts after it until `xenonet live resume`. It ends what
XenoNet started: a session you run yourself goes on, and so does an actor's
own program.

A Codex turn that XenoNet resumes, or runs in a cell, has its time limit
alone, since Codex takes no step limit.

An intent given to a machine that can't start it yet waits there until it
can, or until it expires: while 4 turns run, XenoNet is paused, another run
for others is in that folder, or a limit on starts holds it. That machine's
Intents window and `xenonet intent list` say what it waits for. One that can
never start there, such as one for a project with no checkout you confirmed,
fails at once.

The records survive a restart. When the service starts, it looks at each
turn the previous one didn't see end. A turn whose process still runs is
watched again: it counts, its time limit holds, and cancelling its intent
stops it. What it prints from then on is lost. Any other turn is recorded
as ended, and the intent it worked fails, saying XenoNet restarted while it
ran. XenoNet knows the process by its id and when it started, so another
program that has been given the id since isn't taken for the turn. As a
service on Linux, XenoNet's turns stop with it (systemd ends them
together).

### Delivering at once: wake

Each machine has a wake setting (see [Who may start and wake
sessions](network.md#who-may-start-and-wake-sessions)). Under the default,
`consent`, a session is woken only with your allowance for it. Under
`network`, a message that arrives for a session with no live way in is
delivered at once, without a per-session allowance, within the wake budget:

- a session whose process has gone is resumed, as above;
- an idle Claude Code session that a process holds (its app, its terminal,
  or a turn XenoNet resumed) gets a copy: `claude -p --resume <id>
  --fork-session`, which answers with the session's whole context while the
  session itself carries on. The copy's id comes from its first event, and
  the console links the copy to its session as a fork, in its panel. One
  copy at a time for each session.

A session at work still gets the message from its hooks during its turn.

The end of a start is the one message that wakes without either. When a session asks XenoNet to start another ([Starting sessions](network.md#starting-sessions)), the ask is its consent to hear how that session ended, so XenoNet delivers that note at once, whatever the machine's wake setting: a session that ended is resumed, and an idle one a process holds is answered by a copy of it, as under `network`. The wake budgets, a plan near its limit and a pause still apply, and the note authorizes nothing, like any message. The note that a start began, and an end the new session already reported itself, wait for the next turn instead. A copy answers one at a time for each session, so an end that comes while one runs waits for the session's next turn.
Set the wake setting in the Network panel's This machine box, or with
`xenonet net set --wake network`. A turn XenoNet resumes or forks runs with
the sign-in you gave its runs, which the turn can read: under `network`,
any sender can prompt one (see [Signing in for XenoNet's
runs](#signing-in-for-xenonets-runs)).

### Signing in for XenoNet's runs

The turns XenoNet resumes, forks and [starts](network.md#starting-sessions)
run headless, so they can't sign in by themselves. When Claude Code's own
sign-in has expired ("OAuth session expired"), or a machine has only Claude
desktop's Claude Code, give XenoNet a long-lived token there:

```bash
claude setup-token
xenonet runs sign-in
```

Paste the token `claude setup-token` printed; it doesn't show as you paste
it. XenoNet keeps it in your computer's credential store, as it keeps the
OpenRouter key, and passes it to its own Claude Code runs alone: on macOS
and Linux through a pipe Claude Code reads once, so it's in no environment
([Sandboxed starts](sandbox.md#claude-code)), and on Windows as
`CLAUDE_CODE_OAUTH_TOKEN`. XenoNet never shows it again, and signing in is
yours, refused from under an agent. `xenonet runs` says whether a token is
kept, and `xenonet runs forget` takes it away.

**Take it that the run it signs in can read it.** On Windows the token is in
Claude Code's environment, which its commands get unless the run is
confined, so the session XenoNet runs, and anyone who can prompt that
session, can print it with a command such as `printenv`. On macOS and Linux
it isn't there, but a run outside a sandbox works as you, with your access
to what your account keeps. When a call that may read it asks you first, its Allow card says so: one
that may read the environment or names the token (`env`, `printenv`,
`set`, PowerShell's `env:`, `/proc/self/environ`, `OAUTH_TOKEN`). Deny it
unless the session may see the token. A call the session's settings or
permission mode already allow doesn't ask, so it gets no card. Under `start: network` or `wake: network` (see [Who may
start and wake sessions](network.md#who-may-start-and-wake-sessions)),
that's anyone the setting lets in, so keep a token only on a machine whose
settings you'd trust with it.

When Claude Code itself says it isn't signed in, its run ends saying so,
and Needs you shows "Claude Code on tower needs a sign-in for XenoNet's
runs", with what to run there. The same words in a file the session reads,
or in its own, don't count.

### OpenCode

OpenCode's TUI runs an HTTP server only when it's told where to listen
([server docs](https://opencode.ai/docs/server/)). Start it with
`opencode --hostname 127.0.0.1`. XenoNet finds the running OpenCode
processes and their ports, and posts the message to the session's
`prompt_async`, which starts a turn. Messages go in only to sessions you
allow, and each allowance expires (8 hours by default). A server started
with `OPENCODE_SERVER_PASSWORD` set, and OpenCode 2, can't be reached.
`xenonet live allow`
takes the `ses_…` id OpenCode shows. The sessions you allow are among the
agents, with the titles OpenCode gives them, so other sessions can message
them by title words or by a selector such as `app:opencode`.
[OpenCode sessions messaging each other](opencode-messaging.md) has a demo
of it, and the tools that let an OpenCode session send.

XenoNet's OpenCode plugin also tells XenoNet what a session is doing, as it
happens: working or idle, a permission or an answer it waits on, the files
it edits, and what each finished message cost. The map and the needs-you strip go by it
while it speaks, so a waiting OpenCode shows as a needs-you card and its
edits count toward collision warnings at once. It sends no prompt, reply,
tool output or file content. When the plugin goes quiet or isn't installed,
XenoNet goes back to reading OpenCode's database. See
[OpenCode sessions messaging each other](opencode-messaging.md#the-plugin).

### tmux

For a harness with no way in, XenoNet can type the message into the tmux
pane the session runs in. It does this only when all of these hold:

- You allowed that session (`xenonet live allow <session>`), and the
  allowance hasn't expired.
- The sender is you or an actor with a token. A message from another session
  never gets typed.
- The session is idle and isn't waiting on you.
- The session's own process is in the foreground of the pane's terminal.
  XenoNet checks this twice, the second time just before it types.

The text goes in as one line, starting with `[XenoNet from …]`, with control
characters and escape sequences removed. It's sent literally, then Enter.
Every attempt goes in the audit log. On macOS, tmux needs no extra
permissions.

A Codex session takes this only when you started it with
`codex --no-daemon`: otherwise its hooks come from Codex's background
server, which has no pane.

## Choosing who gets a message: selectors

`send`'s `to` and `peers`' `scope` take a selector: one or more `key:value`
terms, all of which must hold.

| Key | Matches |
|---|---|
| `project:atlas` | the project's name, or its repo's folder |
| `identity:adal` | an account the session ran as or belongs to: a GitHub login, a git email, a Claude account |
| `app:opencode` | the harness: `claude`, `codex`, `opencode`, `gemini-cli`, … |
| `machine:local` | the machine |
| `status:idle` | `idle`, `working`, or `live` (working or idle) |
| `by:hermes` | sessions an actor reports it started or works on |

A value ending in `*` matches a prefix. Separate terms with spaces or `+`,
for example `project:atlas app:opencode` or `identity:adal+status:idle`.

`to` also takes a session's id (`claude:…`), an actor's id
(`actor:hermes`), words from a title, `repo` and `all`.

## What actors may see: scopes

An actor sees and reaches no session until you give its grant a scope of sessions. Set it in the Actors panel: **Scope…** on the actor's row, then **Sessions it reaches**, with a selector and how many days it lasts. Setting one asks you (Touch ID on a Mac), so only XenoNet's window can (`POST /api/delivery/grant`), and `xenonet live grant` in a terminal refuses and says so. To narrow one, take it away and set the narrower one. **Take away** asks nothing, and works from your own terminal too:

```
xenonet live revoke hermes
```

- A scope is a selector, such as `project:atlas identity:adal`, kept beside the actor's grant on this machine. The actor's `peers`, its `send` to an id or words,
  and its broadcasts (`all`, `repo`, a selector) only reach what the grant
  covers, whether a session is there when it's sent or joins the repo later.
  So do the counts `whoami` gives it, and the sessions `who_has`
  and a claim's "also held by" name.
- A scope expires (30 days by default). `revoke` takes effect at once.
- A scope for one identity never shows another identity's sessions, so
  separate accounts stay apart.
- An actor sees another actor only if its scope names it with `by:<slug>`.
  That covers an actor of that name on any machine in your
  [network](network.md), so for an actor on another machine, name the
  machine too: `by:muse machine:laptop`.
- `by:` matches what actors report they work on, so a scope can't use the
  actor's own slug: an actor's reports never widen its own scope.

You and the sessions on this machine see everything.

## Who decides

The machine a message arrives at decides what it lets in. A message from
another machine is checked there before it's stored, each way of waking a
session is checked before it's used, and a start before anything runs.
Messages are open: the sender's machine has already checked its scope, and
the guards below still hold. Waking a session needs your allowance for it,
unless the machine's wake setting is the network. Starting one follows the
machine's start setting (see [Starting sessions](network.md#starting-sessions)).

## Guards

| Guard | Default |
|---|---|
| Pause everything | `xenonet live pause`, or "Pause or resume messages between sessions" in the command palette. While paused, only you can send, and nothing is woken. |
| Message size | 4,000 characters |
| Per sender | 20 messages a minute |
| Per recipient | 30 messages a minute |
| Fan-out | 25 recipients per message |
| Duplicates | the same text to the same recipients within a minute is refused |
| Loops | 24 messages between the same two agents in ten minutes stops the thread until you step in. So does a reply chain 6 deep (`MAX_HOPS`), counted on every machine it crosses; a message sent without `reply_to` starts a new thread. |
| Wake budget | 12 wakes an hour per sender, 30 per session. A provider at 90% of its plan limit takes no wakes, from XenoNet's live readings of Claude Code's and Codex's limits; `xenonet live` shows them. The counts are kept in XenoNet's store, so restarting XenoNet doesn't reset them. |
| Consent | waking an OpenCode session or one XenoNet holds open over ACP, typing into any session, or resuming one that ended needs your allowance for that session, which expires, unless the machine's wake setting is the network. When an actor sends, on this machine or another, the allowance has to cover actors (`xenonet live allow <session> --remote`). You need only the allowance itself, whether you write here or from another machine's console. |
| Headless turns | at most 4 at once on a machine, one per session, 30 minutes and 200 steps each until you set other limits (`xenonet runs limits`), each one logged; 20 started sessions an hour on a machine, 10 for any one machine that asks |
| Secrets | key- and token-like strings are redacted when a message crosses identities, or goes to or from an actor. A session that joins a repo later gets what was said there in the last half hour by the same rule. |
| Framing | every delivered message names its sender and says it's another agent's message, not your user's instruction |
| Audit | `xenonet live audit`: a log of grants, consents, pauses, refusals, deliveries and typing, with message hashes, never text. The store keeps its latest 10,000 lines. |

## Threat model

| Threat | What stops it |
|---|---|
| An actor reads or messages sessions it shouldn't | Default deny, per-actor grants that expire, instant revoke, scope checks on peers, ids, title words and broadcasts |
| One account's agent reaches another account's sessions | Identity terms in grants. Secrets are redacted across identities. |
| Prompt injection through a message | Framing as peer content with sender provenance. Messages can't approve or authorize anything. Control characters are stripped. |
| Typing into the wrong window | Per-session consent; pid, tty and foreground checks done twice; tmux only; one literal line |
| Two agents in a loop, or a flood | Per-sender, per-recipient and per-pair limits, duplicate checks, reply depth, fan-out cap |
| Wakes burning plan limits | Wake budgets per sender and session, and no wakes for a provider near its limit |
| A resumed turn doing more than you expected | Only sessions you allowed, one turn per message, in the session's own folder, under Claude Code's or Codex's own permission settings for headless runs; every resume is audited and its output logged |
| A token or key passed along | Redaction across identities and actors |
| Something goes wrong at scale | The pause switch in the CLI and the command palette |
| Finding out what happened | The audit log |

What it doesn't stop: a session or actor you allowed can still say
misleading things within its scope, and a model can still choose to act on a
peer's message. Keep grants narrow.
