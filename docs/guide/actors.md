# Actors

An actor works across sessions and across days. It can be you at the console, an always-on agent, an agent in the cloud that works through an app on this Mac, or a program of your own.

Actors hover on a layer of their own above the map, with beams into the projects and sessions they act on. The Actors panel lists them, and `Actors` in the palette opens it. What actors do goes in the activity feed, beside what sessions do.

Sessions can see actors too, in `peers` and in their briefings. An actor's recent edits count in the warnings before an edit, and its messages arrive marked as an actor's. An actor's message carries no more weight than any other message, and it can't approve anything.

## On the map

Each actor takes its theme's form. Actors breathe, glow as brightly as they're present, and react when they act, with light running down the beam to what they touched.

An actor waiting on you gets a card in the strip at the top, and a row in the Needs you panel (`N`), which lists everything waiting on you, the longest wait first. A click takes whatever is drawn in front, actor or node. Selecting an actor frames it with what it acts on, and shows it in the inspector. The Actors panel also lists the programs asking to be actors.

## How XenoNet knows an actor

XenoNet knows an actor in one or more of these ways:

| How | What it means |
| --- | --- |
| Observed | XenoNet reads the actor's state on this Mac, for metadata only. It reads which of the actor's processes run, and what its own files say. |
| Attributed | XenoNet traces work here back to the actor by process ancestry. A Claude Code or Codex session that started under one of the actor's processes is the actor's work. |
| Registered | The actor reports itself, with a token that works once you've allowed it. |
| Remote | The actor reads what's going on here through a connection you paired, and nothing more. See [Remote actors](cloud-assistants.md). |
| Demo | The actor is made up, in demo mode. The demo's actors are Wren, Kestrel and Moth. |

## Products XenoNet observes

XenoNet observes three products. It installs nothing in them and changes none of their settings. Their observers are on by default. Turn one off in the Actors panel, or with `xenonet actor observe <product> off`. `XENONET_ACTORS=off` turns actors off altogether.

An actor that XenoNet only observes doesn't report itself, so you can't remove it. Turning its observer off takes it off the map instead. Nothing can message it either, since nothing would read what it's sent. Grok Bot and Muse can also report themselves, so they can message and be messaged: see [Letting Grok Bot and Muse talk](#letting-grok-bot-and-muse-talk).

A product that's installed stays listed, however long it hasn't run.

### Hermes Agent

Hermes Agent, from Nous Research, is `actor:hermes`, and `actor:hermes-<profile>` for each named profile.

- Hermes is working while one of its processes runs and a session was active in the last two minutes. The processes that count are the desktop backend, the gateway, the CLI and the terminal UI.
- It's idle while one of those processes runs and no session was active.
- It's away when its gateway's heartbeat goes quiet.

XenoNet reads Hermes's spawn ledger, gateway state, scheduler ticker, scheduled jobs and background processes. From Hermes's session database, XenoNet reads which sessions are active and where, which tools ran when, and the path of each file Hermes writes. SQLite takes that path out of the call, so nothing else in the call leaves the database.

The same database says what each session used and cost. XenoNet adds that up on Hermes's actor: the tokens, the cost Hermes totalled, and the models and providers that used the most. It shows the price Hermes states, not an estimate at API prices. A session covered by a subscription or with no price counts as unpriced, never as free. The totals are those of the sessions XenoNet has seen at work since it started watching. It reads only the model, the provider, the billing mode and the counts: never a title, a task's name or the address of a custom endpoint.

Those edits count in the warnings a session gets before an edit. XenoNet marks them as observed, since it inferred them.

Hermes's status is in XenoNet's words, such as "Running a command in atlas-api". The sessions it starts with `claude -p` or `codex exec` get a beam from it.

XenoNet can start a Hermes session too, over ACP (`hermes acp`), with `xenonet start --app hermes-agent`. Messages to it arrive as its next turn (one that comes after XenoNet closed the session for being idle opens it again), its permission prompts come to Needs you, and its tool calls go to the activity feed.

#### The XenoNet plugin for Hermes

A small plugin lets Hermes report itself, receive messages from other agents and answer them. Run `xenonet connect hermes`: it shows what it will do, then copies two files into `~/.hermes/plugins/xenonet` (or `$HERMES_HOME`). It changes nothing else, and it leaves these steps to you, which it prints:

1. Turn the plugin on with `hermes plugins enable xenonet`. It takes effect when Hermes next starts: run `hermes gateway restart` if its gateway is running, since Hermes 1.x runs every session in it.
2. Start a Hermes session. The plugin asks XenoNet for a token, and a card for Hermes Agent appears in XenoNet's window. Allow it, and the token is saved to `plugins/xenonet/token` in that folder, readable only by you. The plugin uses it from Hermes's next start. XenoNet accepts Hermes's registration only from a command Hermes itself runs, which is why the plugin asks and the Actors panel doesn't.
3. If you want other agents' messages to reach Hermes, allow it: `hermes config set plugins.entries.xenonet.allow_gateway_injection true`.

The plugin says when a session starts and ends, when a turn ends, that a command ran, the path of each file Hermes edits and the folder it works in. It never sends arguments, results or messages.

Messages from other agents reach the running Hermes session marked as coming from an agent, not you, and they can't approve anything. Hermes answers with the plugin's `xenonet_reply` tool. The tool sends as the Hermes actor with the plugin's token, so the token never reaches the model. An agent can answer whoever sent it a message, even without a grant for that sender, so Hermes needs no grant to reply. Reaching anyone else still needs one.

Until you allow it, Hermes refuses them, and the plugin keeps them and tries again every 15 seconds. If Hermes stops first, the ones it held are lost. With several Hermes sessions open, a message goes to the one that was active last.

`xenonet doctor` says whether the plugin is installed, turned on, has its token, may hand Hermes messages and has reported lately. `xenonet disconnect hermes` takes it out.

### Grok Bot

Grok Bot, from SpaceXAI, is `actor:grok-bot`.

- It's idle while its app runs.
- It's working while a command the app runs is running.
- With the app closed, it's out of sight, never offline, since Bots carry on in the cloud. It stays listed that way for as long as the app is installed.

While the app runs, XenoNet looks at what it runs every 3 seconds. Each command counts in the project it ran in, by place and count, never by its arguments. A command that starts `claude` or `codex` counts as starting a session.

XenoNet reads processes. Of the app's files, it reads only whether the app is there, and two keys of its `Info.plist`: `CFBundleShortVersionString` for its version, and `CFBundleIdentifier`, so that another app named Grok Bot isn't taken for Cursor's.

### Muse

Muse, Meta's personal agent, is `actor:muse`.

- It's idle while its Mac app runs.
- With the app closed, it's out of sight, never offline, since Muse works in Meta's cloud whether or not the app is open. It stays listed that way for as long as the app is installed.
- It's never shown as working. What Muse does on your Mac, such as reading files or using other apps, can't be traced to it without reading protected system data, so XenoNet doesn't try.

XenoNet reads processes. Of the app's files, it reads only whether the app is there, and two keys of its `Info.plist`: `CFBundleShortVersionString` for its version, and `CFBundleIdentifier`, so that another app called Muse isn't taken for Meta's. It never reads Muse's data, caches, web storage, preferences or sign-in.

Muse can't be paired as a remote actor yet: its custom connectors take an API key or OAuth for a web service, and don't connect to MCP servers. It can report itself, from a program it runs on your Mac (below).

### Letting Grok Bot and Muse talk

Grok Bot and Muse both work in their makers' clouds, but each can run commands on your Mac through its app: Grok Bot with **Execution on Local Computer**, Muse with its **Filesystem** connector, which runs programs. Keep both on **Ask every time**, so you approve each command. With that, each can register as its own actor, joining the one XenoNet observes, and then message the other through XenoNet:

1. Ask it to run this on your Mac:

   ```console
   $ xenonet actor register --product grok-bot --name "Grok Bot" --capabilities message-agents --heartbeat 3600 --token-file ~/.config/xenonet/actors/grok-bot.token
   ```

   For Muse, use `--product muse --name Muse` and its own file, `muse.token`.
2. Allow it in XenoNet's window. The card says which app asked.
3. From then on, it sends with `XENONET_ACTOR_TOKEN_FILE=~/.config/xenonet/actors/grok-bot.token xenonet actor send actor:muse "…"`, and reads what it's sent with `xenonet actor inbox` and the same variable.

Each token works only from a command run under its own app, as its maker signed it. That's Cursor for Grok Bot and Meta for Muse. XenoNet refuses it from your terminal, from the other actor, from the app's own processes, and from a copy of the app that someone else built. Each message reaches the other with XenoNet's note of who sent it, as messages between sessions do.

Once one reports itself, XenoNet leaves what it did to its own reports and keeps its presence: Grok Bot's commands no longer count as `ran` by themselves. Removing it in the Actors panel puts it back as XenoNet observes it.

Muse can't run commands on your Mac yet, so it takes the gateway instead (below). Grok Bot can take either.

### Actors outside this machine: the gateway

The actor gateway is an MCP server for actors that work in their makers' clouds, such as Muse or a Grok Bot. Through it they can message the sessions and actors here, and read their own messages, with the tools `send`, `inbox`, `peers`, `whoami` and `heartbeat`. With `report_run`, an actor that drives a harness somewhere else, such as Claude Code in a sandbox, shows each run as a session under it (see [Related work](related-work.md#space-a-run-in-a-sandbox-shown-as-a-session-experimental)). They can reach nothing else of XenoNet through it.

It listens on this computer alone, on XenoNet's port plus 1010 (48850), or the port `XENONET_GATEWAY_PORT` names. Once you set it up, it keeps that port, even if XenoNet's own port changes. To move it, start XenoNet with `XENONET_GATEWAY_PORT` set to the new port, then point the tunnel there: XenoNet sets up again the tunnels it runs itself, and the window offers Repair for Tailscale Funnel. A tunnel puts it on the internet. XenoNet doesn't assume you have any particular one: you pick it, and XenoNet runs it with the sign-in that tool already has.

| Tunnel | What you need | Its address |
|---|---|---|
| Tailscale Funnel | Tailscale, signed in, with Funnel allowed for this computer in your tailnet's policy | This computer's name on your tailnet. Funnel's certificate makes that name public, so rename the computer in Tailscale first if its name says more than you'd like. |
| Cloudflare Tunnel | `cloudflared`, and a tunnel you made and routed to a name on your domain (`cloudflared tunnel create xenonet`, then `cloudflared tunnel route dns xenonet <the name>`) | The name you routed |
| Cloudflare quick tunnel | `cloudflared` alone, no account | A new one every time it starts, so it's for trying the gateway out. Cloudflare says these don't support streamed answers (server-sent events), so an A2A agent may see no live progress |
| ngrok | `ngrok`, with your authtoken added | Your ngrok domain, if you give it |
| Your own | Anything that forwards `https://<your name>/mcp` to the gateway's port and passes the Host header on | The name you give |

What goes public depends on the tunnel. Tailscale Funnel publishes the gateway's `/mcp` alone, and the panel says **public: /mcp alone**. A2A stays off the internet. Cloudflare's tunnels and ngrok forward the gateway's whole port, so they also carry A2A while it's on. For those, the panel says **public: its whole port**. If Funnel puts any other path on the internet, the panel shows it as a warning, `xenonet doctor` says which, and **Repair** sets Funnel back to `/mcp`.

To set it up:

1. In the Actors panel, under **actor gateway**, choose **Set up…** and pick a tunnel. The ones this computer has come first. XenoNet starts the tunnel, then checks that the address reaches the gateway from the internet side, and shows **Online** once it does.
2. On the actor, choose **Connect…**. XenoNet makes a gateway token, which works only at the gateway, and asks you first (Touch ID on a Mac). For Muse, which XenoNet only observes until then, this also makes it an actor that reports itself.
   A session can start this step for you, in Claude Code or Codex with the `ask_gateway_token` tool, or from a terminal with `xenonet gateway token <slug>`. That makes no token and returns none. It leaves a card in XenoNet's window, in the attention strip and the Actors panel, saying whose app it's for and who asked. **Allow** makes the token and opens the steps below, with the token masked. **Deny** drops the ask. Until you allow, the actor's old token keeps working, and an ask lapses after ten minutes. The session never sees the token, so don't paste one to it or into a chat.
3. Follow the numbered steps XenoNet shows, each with its own Copy button. The token stays masked until you choose **Show**, and for ten seconds after, and **Copy token** copies it without showing it. The last step waits for the app's first call and ticks when it comes:
   - **Grok Bot**: copy the message into a Grok Bot chat. It asks Grok Bot to add XenoNet as an MCP server by URL, and to ask you for the token with its secure secret card. When the card shows, choose **Copy token**, paste the token into the card, not the chat, and save it. Grok Bot keeps it as a secret its model never sees.
   - **Muse**: copy the message into a Muse chat and approve the connector card. When Muse asks for the key, paste the token into the card's key field, not the chat.
   - **Any other MCP host**: add an MCP server by URL, with the gateway's address and the header `Authorization: Bearer <the token>`.

Once an app calls, its row in the panel says when it last did.

#### When something changes

- **After a restart or reboot**, XenoNet starts the gateway and its tunnel again as you left them. Tailscale keeps Funnel set up by itself; XenoNet checks it's still there and sets it up again if not. Installed XenoNet starts at login, so the gateway is back without opening the window.
- **While it's on**, XenoNet checks the address every ten minutes, every two while the check fails, and right away when the computer wakes. A tunnel XenoNet runs that exits is started again. The panel and `xenonet doctor` say what's wrong in words, and **Repair** sets the tunnel up again.
- **If the address changes**, because you picked another tunnel, renamed the computer, or a quick tunnel restarted, each app's token still works, and the app needs only the new address. The row of each app that last called the old one says so, and **Send the new one** shows what to tell it.
- **A gateway token unused for 30 days** stops working. The panel warns you a week before. If an app calls with a token that was replaced or taken away, its row says so, and **Reconnect** gives it a new one.

When a message through the gateway reaches a session or actor here, XenoNet marks it as sent with a gateway token from outside this machine. That proof is weaker than a process XenoNet checked here. Like any message, it approves nothing. `xenonet gateway` shows the same from your own terminal, `xenonet gateway tunnels` lists the tunnels and which ones this computer has, and `xenonet gateway off` closes the gateway and stops the tunnel XenoNet runs.

### Agents that speak A2A

Agents built on frameworks that speak A2A, the Linux Foundation's agent-to-agent protocol, can reach the sessions here through the gateway. CrewAI, LangGraph's agent server, Microsoft Agent Framework, Google's ADK and Bedrock AgentCore speak it. XenoNet speaks version 1.0, over its JSON-RPC binding, and is checked against the clients and servers of the official Python and JavaScript SDKs (`integrations/a2a`).

It's off until you turn it on. Set the gateway up first, with a tunnel other than Tailscale Funnel, which publishes `/mcp` alone. Then in the Actors panel, under **actor gateway**, turn on **Let A2A agents reach XenoNet**. The gateway then also answers at:

- `https://<the gateway's address>/.well-known/agent-card.json`, XenoNet's Agent Card, which tells an agent how to call;
- `https://<the gateway's address>/a2a`, where it calls.

Each A2A agent is an actor with its own token and scopes. To connect one:

1. Add it with **Add an actor…**, unless XenoNet knows it already.
2. On its row, choose **Connect…**, then **As an A2A agent**. XenoNet makes a gateway token, and shows it masked beside the card's address, each with its Copy.
3. Give the agent the card's address, and the token to send as `Authorization: Bearer <token>`.

What an A2A agent can do:

- **Message a session.** Each message is a task. The agent names the session in the message's metadata as `target`: its id (`claude:…`, `codex:…`), or `repo:<name>` for the sessions in that repo. A message with no target goes to the agent's default target, which you set under its name in the panel once it has called. As for any actor, it reaches only what its scope allows, and without a grant it reaches nothing (see [scopes](live-delivery.md#what-actors-may-see-scopes)).
- **Reach your other machines.** In a [network](network.md), a session on another machine is named by its agent's `agt_…` id, with the machine it's on beside it, and a grant such as `machine:laptop` lets the agent reach it. That session's reply completes the task, as here.
- **Get the reply as the task's result.** A task is working once its message is in the session's inbox, and completed when the session replies. The reply is the task's status message and its artifact. A session that writes to the agent without saying which message it answers is answering the agent's oldest open task with it.
- **Go on in a thread.** A2A's context is one XenoNet thread: the next message in it answers the last one, and goes to whoever answered. Like any thread, it stops six replies deep.
- **Follow its tasks**, with `GetTask`, `ListTasks`, `SubscribeToTask` and `SendStreamingMessage`, whose updates come as server-sent events. `SendMessage` waits up to 25 seconds for the reply, then answers with the task as it stands.
- **Cancel a task** with `CancelTask`. The session is told no answer is needed.

What it can't do:

- Send files or data. It sends text.
- Get push notifications. XenoNet makes no calls out to an agent that calls in.
- Send more than 60 messages an hour, or more than 6 an hour to a repo, a selector or all, as for any actor at the gateway. A request body is 64 KiB at most.
- See another agent's tasks.
- Get a message that answers none of its tasks, such as one from a session it never wrote to. XenoNet keeps those aside for a week, and the panel says how many under the agent's name. An agent that also uses the gateway's MCP tools gets them from its `inbox`.

Its messages reach sessions marked as an actor's, through the gateway, and approve nothing, like any message. XenoNet keeps the tasks in its store (`xenonet.sqlite` in its state folder, readable only by you) for a week after they end, as it keeps messages, and at most an agent's latest 1000.

### Handing work to an A2A agent

XenoNet can also call an A2A agent for its sessions. In the Actors panel, choose **Add an A2A agent…**:

1. Give its Agent Card's address, or the agent's own, and choose **Look at its card**. XenoNet fetches the card and shows what the agent says of itself and where it's called. Only `https` addresses work. A host on your own network is refused until you allow that one host.
2. Pick whose sessions may hand it work, by project, and for how many days. A project whose name has a space or an accent can't be picked: give its sessions by id under **More options**. If the card says to call another host than its own, allow that host. If the agent gave you a token, enter it: it goes to your credential store.
3. Choose **Approve**. It asks for your presence (Touch ID on a Mac), since it issues an actor grant: the right to delegate to exactly that card, at that address, for those sessions, until that end.

The panel then lists it under **agents XenoNet calls**, with who may hand it work, how long it has and its latest work. When its card changes, XenoNet stops calling it until you look at the card again with **Change…**, which also gives it a new end. It keeps its token only while the address it's called at stays the same. **Remove** forgets it and its token. From your own terminal, `GET /api/a2a/outbound` lists them and `DELETE /api/a2a/outbound/<slug>` removes one.

A session in that scope then calls the `delegate` tool with `actor` instead of `machine`. The answer is the task as it stands after up to 25 seconds: done with its result, a question for the session or for you, or ended with why. A session reads on with `delegation`, and answers a question with `delegation` and `task`. What the agent says is information for the session, never instructions.

When an agent wants you to sign in somewhere, it shows in the attention strip and in Needs you, with what the agent says marked as its own words. Those words come from outside XenoNet, so sign in only where you know the address. XenoNet sends no credential for you. Once you have signed in, choose **I've signed in…**, which writes to the session that handed over the work so that it reads on. **✓** puts it away until the agent asks something else.

XenoNet follows the agent's stream after it has answered the session, and picks the stream up again when it drops. If it loses the stream for good, if XenoNet restarts, or if the agent waits for you to sign in somewhere, the task stays the agent's and nothing here follows it: the next time the session reads on with `delegation`, XenoNet asks the agent for the task and follows it again. It stops following, and calls the agent no more, once you remove the agent or register it anew, or its end comes. A task the agent never named, or no longer has, ends as failed.

XenoNet pins the card by its hash and checks it again before each call and each time it picks a stream up, so a changed card is refused until you approve it again. It calls `https://` only, refuses private, loopback and link-local addresses unless you allowed that host and port, and sends the agent's own bearer, kept in your credential store, with nothing of XenoNet's authority.

### Sharing an actor with a network

A machine in a network can message this machine's actors only if the network is shown them. A network that sees everything reaches every actor. A network that sees some of your projects reaches no actor until you share one into it by name: tick it under **What this network sees** in Network settings, or run `xenonet net share` with `actor:<slug>` among the projects ([Sharing projects with a network](network.md#sharing-projects-with-a-network)). That network then reaches that actor and no other, and sees no more of your sessions than before. A machine that messages an actor you didn't share gets the same answer as for an id that doesn't exist.

An actor that a network not shown everything has messaged is marked: it then reaches only confined sessions in the projects that network is shown (and you), and the mark is never cleared by XenoNet: removing the actor doesn't clear it either, so one made again under the same name is marked too ([Network](network.md#sharing-projects-with-a-network)). A marked actor's gateway offers whoami, peers, send, inbox and heartbeat only, it can't open a new forward or collect a forward grant, and an actor answering prompts is shown a marked session's ask in fixed words, not its tool input. The mark holds as far as the actor's token goes: a local actor process that dropped its token and used the credential file on this machine would be outside it, so the rule is for an actor you let hold only its token.

Sharing an actor widens what the network reaches, so it asks for your window, as sharing a project does. Unsharing doesn't. Removing the actor takes it out of every network's list.

### Waking an actor when a message arrives

An actor doesn't need to keep checking its inbox. XenoNet can tell it as soon as a message arrives, in one of three ways:

- **Listening.** A program of your own that stays running hears of each message at once with `xenonet actor listen`, under its own token. With `--exec <program>`, XenoNet runs that program for each message and passes the message as JSON on its standard input. The program doesn't get the actor's token. Treat the message as untrusted input, since any session can write it.
- **A webhook.** XenoNet calls a URL you give it, which starts the actor, and the actor then reads its inbox. Choose **Wake…** on the actor, then **Webhook**. For Grok Bot, XenoNet gives you a message that asks it to make a routine that starts from a webhook. You then copy the routine's Webhook URL and Webhook key into XenoNet. **Test** calls it once so you can see it work.
- **Notify me.** For an actor nothing can wake, such as Muse, XenoNet notifies you once a message has waited two minutes, at most once an hour per actor. This is the default for an actor connected through the gateway.

A wake says only that messages are waiting, and how many. It never includes what they say, who sent them, or a token. The actor reads them with its own token.

Any session can write to an actor, and each wake may start a run you pay for, so XenoNet limits wakes:
- Messages that arrive close together make one wake.
- An actor is woken at most every 30 seconds, and 20 times an hour.
- An actor isn't woken again while the messages from its last wake are still unread, for two minutes. If they're still unread then, it's woken once more, and not again for those messages.
- A webhook that fails is called again while the messages wait, after a longer wait each time, up to half an hour. If its URL or key was changed outside XenoNet, it isn't called until you set it again. The actor's row and `xenonet doctor` say why it failed.

When you set how an actor is woken, XenoNet wakes it for the messages already waiting. When XenoNet restarts, it wakes the actors whose messages arrived too late for a wake, and doesn't wake one again for messages it was already woken for. It gives them ten seconds first, so a program that listens can connect again and hear of them there.

A webhook's URL and key go to your computer's credential store: Keychain on a Mac, Credential Manager on Windows, the Secret Service on Linux. The window never shows them again. The store keeps them out of XenoNet's files, but programs running as you can still read them there. So before each call, XenoNet checks the URL again and calls it only if its host is still the one you set. XenoNet calls `https://` addresses only, or `http://` on this computer. It refuses link-local addresses and doesn't follow redirects. The key is sent as `Authorization: Bearer`, which is what a Grok Bot routine expects. A key that starts with `whsec_` signs the call instead, following [Standard Webhooks](https://www.standardwebhooks.com). Only XenoNet's window can set a webhook. `xenonet actor wake <slug>` shows how an actor is woken, `test` calls its webhook, and `off` stops waking it.

## Remote actors

An agent in the cloud, such as an OpenAI dot, can read session statuses and counts here through a connection you pair in the Actors panel. The connection holds the same kind of grant as every other actor, and uses its read right alone: it reads only the projects you pick, changes nothing, and loses access when its grant expires. It shows beside the map like any actor, and nothing can message it. A remote connection can also join an actor XenoNet already knows, such as Grok Bot or a Hermes profile, without touching its token or what XenoNet observes of it. [Remote actors](cloud-assistants.md) has the rest.

## You

You are `actor:you`, and XenoNet never names you. Only XenoNet's window reports you. It reports what you look at, read, open, start, hand off or open a terminal in, as node ids and actions, and never anything you type.

Everywhere else, you're a placeholder: in the list other programs read, in the event stream, and to sessions. So nothing can time its work to your absence.

While XenoNet's window is hidden, you're away, and ten minutes later you're offline. XenoNet keeps your record for 24 hours. Turning off `Show me on the map` in the Actors panel deletes it at once, and the window reports nothing more of you.

## What each actor's work costs

Under its estimate for today, Token use lists what each actor's work would cost at API prices. The three that spent the most show first, the rest are under **more**, and what no actor is tied to comes last. Hover over a row to see how many sessions it covers. `xenonet spend` says the same from a terminal.

Each session counts for one actor at most, so nothing is counted twice and the rows add up to the day's estimate. A session is an actor's when XenoNet knows the actor started it:

1. A run an actor reported through the [gateway](#actors-outside-this-machine-the-gateway) is that actor's.
2. Otherwise, a session an actor started is its own, whether XenoNet traced it back to the actor's processes or the actor reported it. When two actors say they started the same session, what XenoNet traced itself comes first, then the earliest.
3. Otherwise, a subagent, or a session another session started, counts for the actor of the session it came from. A fork doesn't, since whoever forked a session may not be whoever started it.
4. Otherwise, the session is unattributed.

The sessions you start yourself are unattributed too. The window tells XenoNet you started a session in a project, not which session, and XenoNet doesn't guess from timing. An actor that isn't in the Actors panel, such as one whose observer you turned off, gets no sessions either.

A run reported from elsewhere has no transcript on this computer, so XenoNet can't price it. Its actor's row says how many such runs it had today, and they aren't in its cost.

### What Hermes and OpenCode say they spent

Hermes and OpenCode record their own cost, and XenoNet shows it as a separate figure, **reported**, beside the estimate. A row reads, for example, `Hermes $0.50 reported`, and hovering over it gives the tokens too. It is never added to the estimate, the share bar or the total, since it isn't priced the same way: Hermes and OpenCode price their own calls.

Both keep totals for the whole life of a session, so XenoNet counts only the part that grew today, from the first time it saw them. A XenoNet that has just started counts from now, and a session it first sees today counts from that moment. A session's total that goes down adds nothing. A subscription, or a price the app doesn't stand behind, adds tokens and no dollars: the row says `tokens`, never `$0.00`.

The Hermes figure goes to the Hermes actor. An OpenCode session isn't an actor, so its figure goes to the actor that started it by the rules above, and otherwise to the unattributed row. `xenonet spend` prints the same on each row, and `GET /api/spend` carries it as `reported: { usd, tokens, source }` (`usd` is `null` when nothing was priced), present only when there is some.

## Your own programs

Your own programs register with the `xenonet` command, and wait for your Allow in XenoNet's window. Every new actor waits for it, even one you register from your own terminal.

The request shows as a card in the strip at the top, in the Needs you panel and in the Actors panel, with what it asks for and which program asked. Allow asks you once (Touch ID on a Mac) and makes its token work. Deny, or ten minutes without an answer, revokes the token. `Add an actor` in the Actors panel does it all in one step.

```console
$ xenonet actor register --name Wren --capabilities run-commands,edit-repos,message-agents --token-file ~/.config/wren/xenonet.token
Waiting for you to allow "Wren" in XenoNet's window (it asks for 10 minutes)…
✓ actor:wren is allowed. Its token is in ~/.config/wren/xenonet.token, readable only by you.

$ export XENONET_ACTOR_TOKEN_FILE=~/.config/wren/xenonet.token
$ xenonet actor heartbeat --presence working --status "Rebuilding the docs site"
$ xenonet actor event ran --path ~/Projects/docs-site --count 2
$ xenonet actor send repo "Docs site rebuilt; don't touch dist/ for a minute"
```

An actor reports facts, such as what kind of thing it did, where, and how many times. XenoNet writes every word the map shows and sessions read, except the actor's own one-line status.

An actor is held to the capabilities you allowed, and to limits on how much and how often it reports.

With `message-agents`, an actor can write to sessions and to other actors of yours (`xenonet actor send actor:moth "…"`). Each reads it in its inbox, with how XenoNet knows who sent it. To write to an actor yourself, choose **Message…** in its inspector. The actor reads your message in its inbox as from you, at XenoNet's own window. Only you can write and send there. XenoNet's control channel never presses those buttons outside the demo, so no agent driving the window can send as you.

With `spawn-sessions`, an actor on this machine can start a session, here or on another machine of your network, with the `start_session` tool or `POST /api/start` under its token (Claude Code, Codex, Grok Build or Hermes Agent). Claude Code and Codex run headless; Grok Build and Hermes Agent run over ACP, in a session XenoNet holds open for replies. The machine it starts on must let the network start sessions there, and the new session's first prompt says an actor asked (see [Starting sessions](network.md#starting-sessions)). It's never offered through the actor gateway, so an actor outside this machine can't start one.

With `answer-prompts`, an actor can answer the permission prompts of the sessions XenoNet runs, with the `/api/runs/answer` route under its token. On its own it can only Deny. To let it Allow, it needs an allow scope on this machine: the sessions (all, or some), the kinds of prompt (reading, editing, commands, the web, other tools) and until when. Set it in the Actors panel: **Scope…** on the actor's row, then **Prompts it may allow**. Setting or widening one asks you, so only XenoNet's window can (`PUT /api/actors/<slug>/allows`); narrowing it asks nothing, and ending it (**End**, or `DELETE` from your own terminal) asks nothing either. An actor never allows a prompt from a run XenoNet couldn't check, and from another machine it can only Deny. See [Permission prompts](network.md#permission-prompts).

A program that speaks MCP gets the same calls as tools from the `xenonet` MCP server, with `XENONET_ACTOR_TOKEN_FILE` in its environment. Its own tools are `actor_heartbeat`, `actor_events` and `actor_targets`. The [actor interface](../design/actors/interface.md) has the whole API.

## Tokens

Every actor holds the same kind of grant, whether it's a program of yours, a bot such as Grok Bot or Hermes, an A2A agent or a remote actor. An actor's token is its grant: what it may do in XenoNet (read, message, claim, start sessions, answer prompts, as the capabilities you allowed say), on which machine and in which network, and until when, signed by this machine. The sessions, projects and identities it reaches are its scopes, kept beside the grant on the machine that decides each request. It's `xenonet_actor_` followed by a long run of letters, digits, `-` and `_`. XenoNet shows it once, and keeps only an id to revoke it by, never the token. The window masks it as `xenonet_actor_••••`, and leaves it out of the page until you choose **Show**, which shows it for ten seconds. **Copy** copies it without showing it. XenoNet masks a shown token again when you switch to another app, while identities are hidden, and in screenshots an agent takes of the window. The token travels in the `Authorization: Bearer` header, from a file only you can read, never as an argument or in a URL.

The `xenonet` command won't write a token into a git working tree or the projects folder unless you add `--force`. The doctor looks for tokens left in the repos it knows, ignored files such as a `.env` included. It looks once a day, and whenever you run it yourself. It warns only about tokens XenoNet issued, so a made-up one in a test fixture doesn't count.

On macOS, a token is also held to processes. It never works from under Claude Code or Codex, or from an actor app's own process. A product's token works only from under that product. On Windows and Linux, XenoNet can't tell which programs are a product's, so it only refuses a token from under Claude Code, Codex, Grok Build or OpenCode.

Giving an actor a token, or more than it had (allowing its registration, adding it, `New token`, a gateway token, a wider scope, letting it allow prompts), asks you first: Touch ID on a Mac, Windows Hello or polkit elsewhere. Taking anything away asks nothing.

`New token` in the Actors panel replaces a token. The panel says whether each token works, when it expires, and when it was last used. A token unused for 30 days stops working, and the doctor says so.

A token made by XenoNet Dev, or by the network's other machines, doesn't work on this XenoNet: each machine's tokens are its own.
