# Using Xenolith

Open Xenolith from the tray or menu bar. For a local installation, open
`http://127.0.0.1:47850/ui/` in your browser and [sign in](access.md#pair-a-browser).
Both windows load the same Rust and WebAssembly app. The crystal uses WebGPU
when available and falls back to an SVG icon.

Use search for a phrase you remember. Use [Ask](#ask-agentic-search) for an
answer with sources. To check whether an agent saved anything, open
[Inbox](#inbox-and-settings) or [History](#history-and-sessions).

## Search

By default, Xenolith ranks matching sections with BM25. This search runs locally without a model.
Two additions make it find a page by other words than its own:

- **Aliases.** The curator writes an `aliases` line on each page: the other
  words a person would search for it with ("Portugal, travel" on a Lisbon
  trip). Scheduled cleanups add them to existing pages. Search weights them
  like tags.
- **Hybrid search (opt-in).** Each section is embedded once by a hosted model
  through OpenRouter, and a search combines BM25 with the cosine similarity
  of each file's best section (a convex combination of normalized scores).
  Questions lean on meaning (weight 0.9) and a few keywords on words (0.5).
  A query that names a date stays BM25, because embeddings know no dates. The
  query's embedding has 1.5 s; after that, or with no key or no network, the
  search is BM25 alone.

Turn hybrid search on in `config.json`:

```json
"search": { "embeddings": { "enabled": true, "credential": "Xenolith/OpenRouter" } }
```

The API key is read from `OPENROUTER_API_KEY` or, by the `credential` name,
from Windows Credential Manager (a generic credential), the macOS keychain (a
generic password) or the Linux secret service. Xenolith never stores it.
`model` defaults to `google/gemini-embedding-2`; `weight`, `keywordWeight`
and `queryTimeoutMs` adjust the rest. Requests ask OpenRouter for providers
that neither collect nor retain the text, so the pages' sections and the
queries go to OpenRouter and the model's provider under that policy. The
curator embeds new and changed sections when idle;
`xenolith embeddings status` and `xenolith embeddings sync` do it by
hand. Vectors live in `.curator/vectors/<model>/`, and Forget deletes them
all so nothing of a forgotten text survives there. On Windows the service runs
as its own account, which cannot read your credentials, so the tray hands it
the key over a local pipe that only you and the service can open; the service
keeps it in memory, never on disk. The tray first checks that the pipe belongs
to the service's account and to the process `/status` names, so no other
program can receive the key. `/status` shows `embeddings.keyAvailable`;
without the tray running, searches through the service stay BM25.

[docs/search-plan.md](search-plan.md) has the measurements: on the hard
eval set, plain search found 26 of 55 answers first and hybrid search 48 (exact
McNemar p < 0.001), and notes routed to their page went from 4 of 12 first to
12 of 12.

## Ask (agentic search)

Open **Ask** or choose **Ask Xenolith** from the search results. An agent
reads matching pages, activity and notes, then cites the files it used. It runs in the curator process, as you, for the same reason
the curator does: the service account must not have your model sign-in.

- **Model access.** Ask runs Claude Code or Codex with the model selected
  in **Settings**. It uses the curator's choice by default. The read-only
  server (`xenolith serve --read-only`) offers `context_search` and
  `context_read`. The answer includes sources you can open to check it.
- **The queue.** The service writes `.curator/asks/<id>/ask.json`. The worker
  claims it with an exclusive create, and it runs at most 2 questions at a time.
  As the model reports each step (searched for X: N results, read page Y, a remark),
  the worker appends it to `events.jsonl`. At the end it writes `result.json`.
  The window polls `/api/ask?id=&after=N`. **Stop** writes a `cancel` file. A
  question that no worker picks up within 10 minutes expires. If a question's
  worker stops sending heartbeats for 90 s, the question is marked interrupted.
  The worker keeps questions for 14 days, at most 200. While the worker's
  heartbeat (`asks/worker.json`) is stale, the service refuses new questions
  with a 503 and the reason. It also refuses a question that contains a secret.
- **Settings.** The `ask` object in `config.json` takes `model` (default: the
  curator's) and `reasoningEffort` (`low`), the defaults under the window's
  choice (Settings > Models and sign-in), `timeoutSeconds` (180),
  `maxConcurrent` (2), `queueSeconds` (600), `keepDays` (14) and `keepMax` (200).
- **Request log.** The curator writes `kind: "ask"` lines (start, done with
  result, searches, reads, sources, usage). The agent's own tool calls appear as
  `proc: "ask"` lines tagged `ask: <id>`.

## Library and page links

Open a page to see its Markdown, inbound links and previous versions.
Right-click its title to copy a link such as `xenolith://page/weekend-studio`.
Paste it into search and press Enter. The window also accepts
`xenolith::/page/weekend-studio` and `xenolith://machine/local/pages/weekend-studio`.
Opening a link from another app requires an OS handler for the scheme.

## Time zone

Settings shows the IANA time zone detected on this device. Search for a
city or enter a name such as `America/Chicago` and apply it to override
that choice in this browser or tray window. Use device restores automatic
detection. Session days and timestamps follow the selected zone, including
daylight saving time. Dates and times written without an offset in Markdown
stay as recorded.

## History and sessions

- **History** shows the log by day (notes, page changes, or
  everything), with each entry's app and linked pages, and its full text on a
  click.
- **Sessions** lets you filter by project, app, topic or saved title.
  Open a session to see the latest 100 successful memory calls in order.
  The owner can inspect clipped search terms, match counts, read targets
  and saved titles. New personal saves link to the note when available.
  Worker calls show timing and results without their search terms.
  A repository name appears only when an indexed source still matches.
- Clients that send a conversation identifier can switch spaces within one
  session. A connection entry groups calls in one space until the next
  session start. A shared connection may cover several chats. Calls without
  either identifier, hook starts and Ask are excluded.
- **History → Curator review** measures notes marked duplicate, decisions
  that reject or reverse changes, and searches with no matches. Two matching
  events flag a pattern for review. A miss can mean a fact was never saved.
  Use your judgment before changing how the curator files notes.
  **Use this guidance** adds the displayed rule to future filing batches
  across spaces. Compare the counts before and after, and disable the rule
  at any time. The review uses up to 4 MiB from the last 14 days of existing
  request logs and displays at most 60 sessions. It collects no transcript.
  Only fixed rules can be enabled. Their IDs and activation times live in
  `curator-guidance.json` in the state directory.

## Inbox and settings

- **Inbox** shows which notes are waiting to be filed and which changes need your review.
  Open **Filing settings** to pause filing, change approvals or schedule cleanup.
- **Settings** shows what needs attention and how to fix it. Expand **Connection details**
  for the host's local address and memory folder, or **Diagnostics** for the last run and queue.

## Tray and menu bar

`xenolith-tray` runs one instance per session, on Windows (notification area),
macOS (menu bar) and Linux (StatusNotifierItem). It talks to the service only
over HTTP (`GET /status`), so closing the window or quitting the icon stops
neither the service nor, on macOS and Linux, the curator. On macOS it is only in
the menu bar, never in the Dock or the app switcher. It shows healthy, degraded (backlog, failed notes,
curator signed out or erroring, server errors) or down. **Left click** opens the
Xenolith window (below). **Right click** shows the menu:

- Open Xenolith;
- status (version, uptime, queue, last write), and what needs attention, with its fix
  under it;
- open the folder, `index.md` or the logs;
- recent activity;
- pause or resume the curator;
- Curator (sign in to Claude or ChatGPT, look at the agents again, retry or file
  failed notes, restart, its log);
- Start at sign-in;
- copy MCP URL;
- restart service;
- quit.

## Start at sign-in

On Windows the tray has two independent per-user entries,
and neither needs admin rights: the Task Scheduler logon task `XenolithTray`
(runs as you, normal priority, no time limit) and `HKCU\...\Run\XenolithTray`.
Either one starts the tray, and whichever starts second exits. There are two
because the Run value alone has been seen to disappear overnight, removed by
something outside Xenolith. On macOS the entry is a
LaunchAgent, and on Linux it is an XDG autostart entry. The tray checks its
entries every 2 minutes and writes any change, with the time window, to
`logs/tray.log`. The log also records when the tray started and which entry
started it. The tray never re-adds an entry by itself. Restoring its own
persistence is what malware does, and endpoint security treats it that way.
**Start at sign-in > Repair** (`xenolith-tray --do repair-autostart`) or the
installer registers the entries again.

**Tray icon.** Windows 11 puts new tray icons in the hidden overflow (^), and
only you can pin one. To pin it, open Settings > Personalization > Taskbar >
Other system tray icons, and turn Xenolith on. Explorer keeps that choice
itself, so the installer only reports where the icon is.

For headless use, the tray takes these flags:

- `--selftest` prints the state, the start-at-sign-in entries, whether it can
  use the service's owner key, and the menu.
- `--do <action>` runs one menu action: `open-ui`, `open-wiki`, `open-index`,
  `open-logs`, `pause`, `resume`, `copy-url`, `sign-in`, `retry-dead`,
  `file-raw`, `restart-service` or `repair-autostart`.
- `--quit` stops the running tray.
- `--window` opens only the window.
