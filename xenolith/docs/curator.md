# The curator

`xenolith-service curator` runs as you, never as the service. It runs Claude Code or
the Codex CLI with your own sign-in, which the service account must not
have. On Windows the tray hosts the curator and restarts it when
`xenolith-service` is replaced. On macOS and Linux, a launchd agent or a systemd user
unit runs it.

## Agents

A `claude-…` model runs on Claude Code and any other on Codex. The curator looks
for both programs on its `PATH` and in the folders they are usually installed
in, and asks each whether it is signed in. It never reads a credential file.

- **The default** is Sonnet 5.6. When Claude Code can't run here and Codex can,
  it is `gpt-6.1-sol` instead, and it moves back when Claude Code can again. A
  sign-in that turns out to be refused counts as none, so notes keep moving.
- **A model you chose** stays with its maker. If that program can't run, notes
  wait, and the window offers the other one as a button. Your notes don't go to
  another company unless you say so.
- **Signing in.** Sign in to `claude` or `codex` as you always do, and the curator
  picks it up within a second (on a Mac, where Claude Code keeps its sign-in in the
  Keychain, within two minutes, or at once with **Check again**). `xenolith sign-in claude` (or `codex`) and the
  tray's Curator menu do it too.
- **Needs attention.** Open **Settings** to see what needs fixing. You can switch agents,
  copy a sign-in command, choose a model, check again or retry failed notes. `xenolith status` prints the command to run. A usage
  limit ends by itself, so it only shows once notes have waited 30 minutes.

## How filing works

The curator also prepares [project summaries](projects.md#how-workers-learn-from-older-pages)
for automatic worker connections. That pass runs independently of note filing.

- **Isolation, Claude Code.** `claude -p` with no settings, `CLAUDE.md`, hooks,
  plugins, MCP servers or tools of yours, and no saved session. An
  `ANTHROPIC_API_KEY` in the environment is left out, so a run uses the account
  you signed in with.
- **Isolation, Codex.** `codex exec` in its own `CODEX_HOME`
  (`%LOCALAPPDATA%\Xenolith\curator\codex-home`) with `--ignore-user-config`,
  `--ephemeral` and `--sandbox read-only`. It disables plugins, hooks, apps,
  memories, shell and multi-agent tools, and turns web search off. It needs a
  separate home because Codex always loads `~/.codex/AGENTS.md` (our pointer) and
  has no switch to stop that. That home's `auth.json` is a link to your own, so
  one `codex login` serves both. On Windows, where a link needs extra rights,
  the curator's Codex may need a sign-in of its own (`xenolith sign-in codex`).
- **Structured output.** The model returns an edit plan (a JSON schema) with
  three parts:
  - for each page, `create` (full body), `patch` (exact-match find-and-replace
    edits) or `replace`, each with the page's base hash;
  - for each note, a disposition (integrated, log_only, duplicate, ignored) and
    a reason;
  - log entries.

  The curator validates the plan: ids, slugs, hashes, edits that match exactly
  once, and the secret guard on everything the model wrote. If validation fails,
  it asks the model once for a repair. Then it applies the plan
  deterministically.
- **Pages hold the current state.** When a fact changes, the curator updates it
  in place and adds one line to the page's `## History` section: the date, what
  changed and the old value. Verification steps, test counts and timings go to
  the log entry, not the page. A change that would take a page over the soft cap
  (`pageCapChars`, 12,000 characters) gets one repair round, which asks the model
  to move a section to a new, linked page instead. The curator never cuts
  content to fit. It names any page that does not fit in the model's context
  (`contextChars`) in the audit record and in `/status`, and never skips a page
  silently.
- **What is no longer true.** A replaced fact is corrected on every page that
  states it, not only the one the note names. A finished project or a retired
  system is marked `ended`, and leaves session starts and most searches. "until
  2026-11-15" reads "(passed)" once it has. A page's `## History` is folded when
  the page is read (`context_read("slug#history")` opens it). A hint changes
  nothing: it is noted beside the fact. Nothing of this waits for you, and
  nothing is deleted. [docs/stale-facts.md](stale-facts.md) has the rules
  and how well they work.

## Approval and safeguards

- **Trust gate.** Code, not only the prompt, flags a page change in two cases:
  - any note behind it is `external`;
  - its notes are not all yours (`user`, stamped by the server, not claimed by
    an app), and it changes a `preference` page, adds an instruction-like line
    ("Always ...", "from now on", "ignore ..."), or adds a link to anything but
    this machine.

  Content from outside (`external`) may state facts and nothing else, and that
  needs no OK from you. It is filed in a batch of its own, so it never shares a
  prompt with your notes. A page change made from it can't touch a `preference`
  page, add a line that tells an agent or a reader what to do, or add a link:
  the model gets one chance to reword it as a claim ("the vendor's blog says
  ..."), and code then sets it aside, with a line in the log. The note stays,
  marked as outside content wherever it is listed or found. A page with
  some of it carries `external: true`, and reading one says so first. This
  rests on the app saying `external`: a session that logs a web page as its own
  conclusion gets past it.

  Flagged changes go to `.curator/held/<batch>.json`. The **Approvals** setting
  at the top of the window's Inbox decides what happens next:
  - **Automatic** (the default): the curator applies the change in the same
    step that files the batch, and the tray shows the notification "Xenolith
    applied a change". Clicking it opens the Inbox. The tray remembers what it
    announced in `tray-state.json` next to its `tray.ini`, so a restart repeats
    nothing and misses nothing. The Inbox lists the changes from the last 7 days
    under "Applied automatically", each with its reason, its diff and an
    **Undo** button. Undo puts the page back if nobody has edited it since. A
    cleanup that touched several pages (a split) is undone as a whole. A change
    that no longer fits its page (the page changed since) waits under "Needs your
    OK" instead, and the log says why.
  - **Ask me first**: the change waits, the rest of the batch applies, and the
    log says the change is waiting. The Inbox shows each waiting change with its
    reasons, its notes and a diff, and offers **Approve**, **Reject** and **Send
    back**. Send back returns its notes to the curator. `/status` reports "N
    change(s) need your OK", so the tray shows that something needs attention.
    Switching back to Automatic applies everything that is waiting. Without a
    tray, `xenolith held` lists what waits, each as `<batch>:<index>`, and
    `xenolith held approve|deny|refile <batch>:<index>` decides one.

  Deciding a change, Undo, Revert, the Approvals setting and Forget need the
  [owner key](access.md#the-owner-key). An approver never approves a change made from a
  note it submitted itself.

  The setting is `approvals` (`auto` or `manual`) in
  `.curator/settings.json`, so it travels with the folder. A file that cannot be
  read or understood counts as Ask me first, and `/status` names the problem.
  Forget requests always wait for your OK. If an installed folder's `PROTOCOL.md` was never edited, an
  install replaces it with this release's copy.

## Scheduled cleanup

- **Cleanup schedule.** On a schedule, daily at 03:00 by default, the curator
  reviews each page that changed since its last review, one page at a time when
  it has nothing to file. It also reviews a page soon after the page grows past
  the size cap. A scheduled time missed while the computer slept is caught up
  when the curator is next idle. The review sees the
  index, the recent log, and what code checks by itself: broken `[[links]]`,
  orphan pages and size. It looks for contradictions, stale "pending" items,
  time-relative wording, facts the log has since changed, an outdated summary,
  work narration and pages to split.

  With Automatic approvals, the curator applies each cleanup, notifies you and
  lists it for Undo, like any flagged change. A cleanup goes in whole or not at
  all, and what it wrote counts as reviewed, so the page is not reviewed again
  until something else changes it. With Ask me first, the cleanup
  waits in the Inbox as "Proposed cleanup", with a diff, **Approve** and
  **Approve all cleanups**. The first pass after install tidies the pages
  written before these rules. `xenolith-service curator --lint [slug...]` runs a
  review now.

  Change the schedule in the window's Inbox, under the Approvals switch:
  **Daily** or **Weekly** at a time you pick, **Custom** for any cron schedule
  (with its next three times shown as you type), or **Off**. It is
  `cleanupSchedule` in `.curator/settings.json`: a five-field cron expression
  in the computer's local time (minute, hour, day of month, month, weekday;
  for example `0 3 * * 1-5` for weekdays at 03:00, or `0 */6 * * *` for every
  six hours), `@daily`-style shortcuts, `daily`, `weekly` (Mondays at 03:00)
  or `off`. A schedule that cannot be read runs the default, and `/status`
  names the problem. `curator.lint: "off"` in one computer's `config.json`
  turns cleanups off there, whatever the folder's schedule says.

## Revert or forget

- **Revert.** Each curator page change in **History** has a **Revert**
  button. It restores the `.history/` copy if the page is still exactly what
  that batch wrote, which it checks against the audit record's hashes.
  Otherwise it offers to ask the curator, in a note from you, to undo the change
  on the current page.
- **Forget.** Open **Settings** and choose **Remove sensitive text**. It lists every copy of a
  piece of text, with the text masked: pages and their `.history/`, filed notes,
  audit records, held changes, Ask, the log, the inbox and the request logs.
  Then it redacts every copy and leaves a tombstone in `.curator/forgotten/` that
  records how much it redacted, never the text. `xenolith forget "<text>"
  [--yes]` does the same from a terminal. When your own note asks Xenolith to
  forget something (`xenolith note "FORGET ..."`, a note with source `user`),
  the curator records a forget request instead of copying the text anywhere,
  and the Inbox asks for your OK. An app's request to forget is not recorded,
  even when it says you asked. Forget does not rewrite a git history of the folder.

## Filing and recovery

- **Nudge before stopping (opt-in).** The plugin also registers a Stop hook
  (`xenolith hook stop`, for Claude Code and Codex). With `"hooks": {"nudge":
  true}` in `config.json`, the hook asks the model to log what is worth keeping
  before it stops. It asks once per session, and only when the transcript is
  long (`nudgeMinLines`, 30) and has no `context_log` call. Without that setting it
  does nothing.
- **Sources stay reachable.** Each log entry ends its header with a
  `sources: note:<id>` line. `context_read("note:<id>")` opens that note wherever
  it is, in the inbox or in `.curator/done/`, with the curator's disposition and
  the pages it changed. Search covers filed notes and ranks them below pages and
  the log. The window opens a filed note from search or from an activity entry.
- **Concurrency.** Commits take the folder's write lock and re-check every base
  hash. If someone edits a page in the meantime, the curator plans again on the
  new content, up to 5 times, and never loses the edit. Commits go through a
  write-ahead journal, so after a crash at any point the curator completes the
  commit on restart, exactly once.
- **Throughput.** The curator waits until 20 s pass with no new note, but never
  more than 2 min, then files batches of up to 12 notes. Failures back off exponentially,
  from 1 min to 1 h. After 5 failures a note becomes a dead letter, shown in the
  tray and in `context_start`. From the tray you can **Retry** it or **File as
  sent**. When the curator is signed out or hits a usage or rate limit, notes
  wait without using up attempts.
- **Audit.** The curator writes `.curator/audit/YYYY/MM/<id>.json` for every
  filed note. It records what changed, why, the base and new hashes, the
  `.history/` copy, the model and the batch.

## Models and configuration

- Open **Settings** and choose **Models and sign-in**. For the curator
  and for Ask, pick any Claude or ChatGPT model your accounts offer and a reasoning
  level, or keep the default: `config.json`, then the [agents](#agents)' default with
  medium reasoning for the curator, and the curator's model with low reasoning for
  Ask. The lists are Claude Code's and Codex's own, which the curator copies
  into `.curator/models.json` so the window can show them. A model or reasoning
  level the account does not offer is refused, with what it does offer. A
  chosen model the account stops offering shows in `/status`, the window and
  the tray. A change applies from the next run, with no restart. When an agent
  refuses a model, the curator waits instead of failing notes, and tries again
  as soon as you choose another. From a terminal, `xenolith models` shows
  what each one uses, whether each agent can run, and the accounts' models;
  `xenolith models set curator opus --effort high`,
  `xenolith models set ask --effort medium` and
  `xenolith models reset ask` change them (`--force` saves a model the
  list does not have). The choice is `models` in `.curator/settings.json`.
  The tray's Curator menu shows both models.
- **Settings.** The `curator` object in `config.json` (see
  [What goes where](operations.md#what-goes-where)) takes `model` and
  `reasoningEffort` (`medium`), the defaults under the window's choice (without
  `model`, the [agents](#agents)' default), and
  `debounceSeconds`, `maxWaitSeconds`, `batchMax`, `batchChars`,
  `contextChars`, `pageCapChars`, `lint` (`off` turns cleanups off on that
  computer), `maxAttempts`, `timeoutSeconds`, `claudePath` and `codexPath` (`off` never uses
  that program), `claudeConfigDir`, `codexUserHome` and `codexHome`. To pause or
  resume the curator, use the tray menu, or create or delete `.curator/paused`.
- **Command line.** `xenolith-service curator --once` (file what is due, then exit),
  `--lint [slug...]` (review pages now), `--retry-dead`, `--file-raw-dead`,
  `--login-status`, `--asks-only`.

Two parts of the folder are the curator's. `inbox/<id>.md` holds pending notes as
plain Markdown, and you can drop notes there by hand too. `.curator/` holds
keys, state, journal, done, audit, status, and `asks/` for
[Ask](window.md#ask-agentic-search).
