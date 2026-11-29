# The xenonet command

`xenonet` does from a terminal what the console does. It says what XenoNet sees, checks your setup and connects Claude Code, Codex and Grok Build. It works on Windows, macOS and Linux.

`Install the xenonet command` in the palette puts it in `~/.local/bin`, or `%LOCALAPPDATA%/XenoNet/bin` on Windows, as a small script that runs the `xenonet` binary. In a checkout, `node scripts/xenonet.mjs install` does the same with the checkout's build. On Windows, XenoNet's first launch installs it, and Setup puts its folder on your user Path. Elsewhere, if that folder isn't on PATH, the command tells you how to add it.

```console
$ xenonet
● XenoNet 0.1.0 on 127.0.0.1:47840
  Reads     48 projects, 251 Claude sessions, 2,444 Codex threads
  Sessions  1 working, 18 idle, 3 connected to XenoNet
  Actors    1 idle, 1 unknown
  Doctor    everything XenoNet needs is in place (checked 4 min ago)
```

## Commands

| Command | What it does |
| --- | --- |
| `xenonet`, `xenonet status` | Shows which XenoNet is running, what it reads, the sessions at work, what needs you and the doctor's last word. What needs you is in the Needs you panel's order, the longest wait first: sessions waiting on a question or a permission, actors waiting on you, and how many programs ask to join XenoNet, which only XenoNet's window can answer. The actors get a line of their own. |
| `xenonet doctor` | Checks your setup. Each problem comes with a fix, and a failed check exits 1. See [The doctor](#the-doctor). |
| `xenonet logs` | What went wrong lately, by code, with a fix when there's one; works with XenoNet stopped. See [When something goes wrong](troubleshooting.md). |
| `xenonet diagnose` | A summary of XenoNet's state that's safe to share. `--ask` has a Codex or Claude Code session on this computer look at it with you. |
| `xenonet decide` | The decision model XenoNet can ask instead of Codex, and its OpenRouter key, kept in your credential store. See [Decision models](decisions.md). |
| `xenonet refusals` | The provider refusals XenoNet kept: list, show, export for a dataset, add context, scan older transcripts. See [Provider refusals](refusals.md). |
| `xenonet drift` | Lists what has changed in the data XenoNet reads from Claude Code, Codex, Grok Build, Claude desktop and gh since you last looked. It goes by source, and shows shapes, never values. Then it marks that seen, which quiets the doctor. `--all` lists every difference kept. `--exit-code`, for scripts, exits 1 on new drift and leaves it unmarked. See [Drift](how-it-works.md#drift). |
| `xenonet agents` | Lists the sessions at work in the last two hours, with where each is, what it says it's doing, and the files it's editing or has claimed. The actors at work come after them, in a list of their own. `--repo` keeps only those in the current repo. |
| `xenonet who <path>` | Says which sessions and actors have a hand in a file. |
| `xenonet session [words]` | Shows a session's models, tokens, estimated cost, turns and tools. Without words, it shows the latest session in the current folder. With words, it shows the newest session whose title has them. |
| `xenonet spend` | Says about what today's work would cost: Claude Code's and Codex's at API prices, Grok Build's at what Grok recorded, and by actor, with what Hermes and OpenCode say they spent as a separate figure. See [What each actor's work costs](actors.md#what-each-actors-work-costs). |
| `xenonet messages` | Shows what sessions and actors said to each other in the last day. |
| `xenonet live` | Messages that reach sessions as they're sent: what's paused, granted and allowed, who's listening and the last deliveries. `pause` and `resume` stop every message and wake at once, or start them again. `allow` and `disallow` let XenoNet wake, type into or resume one session. `revoke` takes away what an actor's grant may see and message; `grant` widens it, which asks you, so it refuses in a terminal (see [scopes](live-delivery.md#what-actors-may-see-scopes)). `audit` lists the audit log's last entries. See [Live delivery and scopes](live-delivery.md). |
| `xenonet search <words>` | Searches every Claude Code, Codex and Grok Build transcript. |
| `xenonet identity` | A project's rule for the git email and GitHub push account it uses. `rule [folder] --git <email> --push <login>[@host] --claude <email> --chatgpt <email> --mode warn|refuse` sets it, `--clear` removes it, and with no flags it shows it. `check [folder]` prints how the project matches its rule and exits 1 when it doesn't. `hook install` and `hook remove` put a pre-push hook in the repo, or take it out, that refuses a push under the wrong identity. Setting a rule is yours, so it is refused when a session runs it. See [A project's rule](identities.md#a-projects-rule). |
| `xenonet folders [list\|add\|remove] <app> <folder>` | The folders each app is read from, beside the one it keeps by default: Claude Code's and Codex's, for accounts you keep apart. `list` shows them, and the ones that look like another folder of the app, which nothing reads until you add them. Naming folders is yours, so it is refused when a session runs it, and it takes effect when the service starts again. Removing a folder takes XenoNet's hooks out of it at once, and says so. See [Several folders for an app](identities.md#several-folders-for-an-app). |
| `xenonet root [folder]` | Shows the projects folder XenoNet reads and where that comes from, or reads another folder. `--check` only says what XenoNet would find there. `--reset` goes back to `~/Projects`. See [Changing the projects folder](projects.md#changing-the-projects-folder). |
| `xenonet film` | Renders a film of today in a hidden XenoNet Dev window, as a 15 to 30 second story (9:16), and saves the MP4 with no tags. Projects show as star names and no clock appears unless `--names` or `--tokens` say otherwise. It also takes `--seconds`, `--theme`, `--size` and `--out`. |
| `xenonet script record`, `xenonet script run <file>` | Saves what you did in XenoNet Dev as a script, and plays scripts back. See [Driving XenoNet](development.md#driving-xenonet-from-agents-scripts-and-tests). |
| `xenonet theme [name]` | Lists the themes, or switches to one. `xenonet theme copy <theme> <name>` starts one of your own. |
| `xenonet connect`, `xenonet disconnect` | [Connects Claude Code, Codex and Grok Build](agents.md#connecting-your-agents), or takes XenoNet out again, after showing each change. `xenonet connect grok` connects Grok Build alone. `xenonet connect hermes` puts [XenoNet's plugin](actors.md#the-xenonet-plugin-for-hermes) in Hermes Agent's plugins folder and prints the two steps that stay yours; `xenonet disconnect hermes` takes it out. |
| `xenonet actor list`, `xenonet actors` | Lists the [actors](actors.md), with each one's presence and status, what it acts on, and how XenoNet knows it. `xenonet actor show <slug>` adds what one did lately. |
| `xenonet actor register --name <name>` | Asks to add a program as an actor, and waits for your Allow in XenoNet's window, which asks you once (Touch ID on a Mac). Then it writes the actor's token to `--token-file`, readable only by you. |
| `xenonet actor heartbeat`, `event`, `targets`, `status`, `inbox`, `send`, `leave` | These are how an actor reports and acts, with its token from `XENONET_ACTOR_TOKEN_FILE`. |
| `xenonet actor listen [--exec <program>]` | For an actor's program that stays running: it waits for messages and reads each as it arrives. It prints them (JSON lines with `--json`), or runs the program once per message with the message as JSON on its standard input. The program doesn't get the actor's token. |
| `xenonet actor wake <slug> [test\|off]` | How an actor is woken when a message arrives. `test` calls its webhook now; `off` stops waking it. You set a webhook in XenoNet's window. |
| `xenonet actor observe [<product> on\|off]`, `xenonet actor remove <slug>` | `observe` lists the products XenoNet observes, and turns one on or off. `remove` removes an actor that reports itself. An actor XenoNet only observes goes off the map when you turn its observer off. Turning an observer on or off, and removing an actor, are yours to do, from your own terminal. |
| `xenonet gateway` | The [actor gateway](actors.md#actors-outside-this-machine-the-gateway) for actors outside this machine: whether it's on, its tunnel, its address and whether that reaches it, and each app's connection. `tunnels` lists the tunnels XenoNet can run and which this computer has; `on --tunnel <kind> [--host <name>] [--name <tunnel>]` turns it on through one; `check` and `repair` check the address and set the tunnel up again; `address <slug>` says what to tell an app whose address is old; `token <slug>` asks for a new gateway token for an actor, and `off` closes the gateway. `revoke <slug>` takes an actor's gateway token away. Gateway tokens are made in XenoNet's window, so `token` only leaves a card there to Allow, and prints no token. |
| `xenonet assistant` | Lists your [remote actors'](cloud-assistants.md) connections, with each one's projects, expiry and when it was last used. `audit` lists what was read lately, without content. `revoke <grant>` stops one for good, and `disable` turns them all off; both work with XenoNet stopped. Pairing one, and turning access on again, happen in XenoNet's window. |
| `xenonet mcp assistant --grant <grant>` | The read-only MCP server a tunnel client runs for a remote actor you paired. `--fixture` serves made-up data with no XenoNet, to try a client first. |
| `xenonet net` | [A network across your machines](network.md): `create` one, `invite` a machine and `join` from an invite and its code, `remove` or `replace` a machine, `leave`, `share` the projects a network sees, list or change its `relay`s, and `status` and `hosts` to see it. `--network <id\|name>` picks the network when the machine is in several. `set` sets what this machine shares, and who may start and wake sessions here: `--start off\|you\|network\|delegate`, `--wake consent\|network`. With `--on <machine>`, from a window host, it changes another machine's start and wake. Narrowing works here; widening, `invite` and `approve` for what admits or widens ask you (Touch ID on a Mac), so they're XenoNet's window's, and the command says so. See [Who may start and wake sessions](network.md#who-may-start-and-wake-sessions). |
| `xenonet start "<prompt>"` | Starts a Claude Code, Codex, Grok Build or Hermes Agent session with a first prompt: `--on <machine>` another machine of your network, `--in <folder>` a project or folder there (or `~`), `--app claude\|codex\|grok\|hermes-agent`, `--mode` a permission mode, `--network <id\|name>` which of this machine's networks it goes through (needed only when that machine is in two or more), `--confine off\|vendor\|cell` for how confined the run is (`--sandbox` and `--no-sandbox` still say vendor and off) and `--allow <domains>` for what vendor may reach ([Sandboxed starts](sandbox.md)). A start as you is signed by your key, which asks you, so it's made in XenoNet's window and this command refuses in a terminal; a session asks with the `start_session` tool. See [Starting sessions](network.md#starting-sessions). |
| `xenonet intent [list\|make\|cancel]` | Your intents: work you ask for at one machine, done on the machine you name under one of your delegations, which reports what came of it. `list` shows them and how each stands. `make "<goal>" --on <machine> --project <prj_…> [--network <id\|name>]` (the network, when this machine is in several) and `cancel <int_…>` sign as you, so they're made in XenoNet's window (Intents, in the command palette) and this command refuses them in a terminal. The session working one reports with the `intent_note` and `intent_done` tools. |
| `xenonet runs [sign-in\|forget\|domains]` | The Claude Code sign-in for the sessions XenoNet runs itself: `sign-in` takes the token `claude setup-token` prints, unechoed, into your credential store; `forget` takes it away. `domains [set <domain>… \| clear]` shows, sets or clears the domains a sandboxed run that isn't yours may reach (none until you set some; see [Sandboxed starts](sandbox.md)). See [Signing in for XenoNet's runs](live-delivery.md#signing-in-for-xenonets-runs). |
| `xenonet cells [status\|prepare\|runs\|diff\|apply\|discard]` | The cell a start with `--confine cell` begins from, and what its runs brought back. `status` says whether one is prepared behind your wall and which Claude Code it holds. `prepare` makes it, or makes it again: a Lima VM with `bubblewrap`, `socat`, `git` and Claude Code installed, no sign-in in it, which takes a few minutes. `runs` lists the runs kept (seven days); `diff <run>` shows what one changed, escaped; `apply <run>` writes it into your folder, all or nothing, holding config paths back (`--leave-held-out` applies the rest) and leaving a text file whose change the diff can't show until `--with-hidden` asks for it; `discard <run>` removes it. `<run>` is its id, or at least six characters from its start or its end. All are yours, so they are refused when a session runs them. See [In a cell](sandbox.md#in-a-cell). |
| `xenonet svc` | Publishes a local HTTP service to the network's other machines, which reach it through their own XenoNet. `publish <name> http://127.0.0.1:<port> --paths <prefix>` publishes one, `unpublish <name>` takes it off, and `list` shows what this machine publishes. See [Services through the network](network.md#services-through-the-network). |
| `xenonet console <steps>` | Drives XenoNet Dev, to check a change to XenoNet. See [Driving XenoNet](development.md#driving-xenonet-from-agents-scripts-and-tests). |
| `xenonet service` | The background service. `start`, `status` and `stop` start it, say how it is and stop it; `stop` refuses while terminals run, unless `--force`, and holds until `start` or your next login, even when the copy that starts at login was waiting to take over. `install` starts it at login, and again if it stops unexpectedly, under launchd on macOS, systemd on Linux or Task Scheduler on Windows; `uninstall` turns that off. `run` is what they run. See [Keeping the service running](always-on.md). |
| `xenonet setup` | Installs a downloaded Service or Tools package for your account. Run it from the package's extracted folder, as `bin/xenonet setup`. See [Install without Desktop](components.md#install-without-desktop). |
| `xenonet update` | `--check` lists the Service and Tools updates that are available (`--json` gives each as a line of JSON). `xenonet update` shows what would change and asks first (`--yes` skips the question); `update tools`, `update service` or `update all` installs them without asking. The Tools update first, then the Service. Desktop updates in its Updates panel. See [Updates](components.md#updates). |
| `xenonet install`, `xenonet uninstall` | Puts the command on your PATH, or takes it off. |
| `xenonet completion zsh` | Prints tab completion for zsh. Add `eval "$(xenonet completion zsh)"` to `~/.zshrc`, or the `bash` one to `~/.bashrc`. |

Every command takes `--json`, for scripts. A command talks to XenoNet, or to XenoNet Dev when XenoNet isn't running. `--dev`, `--demo` or `--port` picks one.

## Exit codes

A command exits 0 when it did what you asked, 1 when it failed or found a problem, and 2 when you used it wrong, with a line saying how. Failing means the doctor has a failed check, `xenonet status` finds no XenoNet running, or an error. `xenonet drift` normally exits 0; with `--exit-code` it exits 1 when there is drift you haven't looked at, and leaves it unmarked. No other command has that flag.

## The doctor

`xenonet doctor` checks these:

- that Claude Code and Codex are installed and signed in, and Grok Build if you use it
- that the installed Claude Code, Codex and Grok Build are the version XenoNet's readers were last checked against, or newer or older, which it says
- that XenoNet can read their sessions and your projects folder
- git, the runtime, XenoNet itself and the command
- whether Claude Code, Codex and Grok Build are connected, and whether Grok Build runs XenoNet's hooks
- for actors, tokens left in repos or expired, what the observers read, and that tokens are held to their processes
- when the service starts at login, its registration with launchd, systemd or Task Scheduler

Each problem comes with a fix, and a failed check exits 1. With no XenoNet running, `xenonet doctor` runs the checks itself, and skips the ones that need XenoNet.

XenoNet runs the same checks a minute after it starts, and every half hour. When they find a new problem, a chip appears in the alert strip. Unless XenoNet's window is in front, a notification appears too. Either one opens the results, and so does `Check XenoNet's setup` in the palette.

Connected sessions can run the checks too, with the `doctor` tool.
