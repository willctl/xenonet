# MCP tools

Access depends on the [space and grant](access.md). [Automatic workers](projects.md)
can search and read their current project. They skip session setup and
return findings to their parent instead of writing notes.

| Tool | What it does |
| --- | --- |
| `context_start` | the rules in short, the user's preferences, the pages related to `topic`, notes not yet filed, the last things that happened (a line each), and what there is to search for. Use search and read for details |
| `context_search` | BM25 search over sections: each page's intro and its `##` and `###` sections, each log entry, and each note, plus the page's `aliases`. Results cite the section that matched. Filters: `scope` (`all`, `pages`, `log`, `notes`), `since` and `until` dates, and `app`. `queries` takes up to 5 other wordings, searched together and fused by reciprocal rank. With hybrid search on, results also rank by meaning. See [Search](window.md#search) |
| `context_read` | a page, a log day, a note (`note:<id>`, pending or filed, with what the curator did with it), or a file under `pages/`, `log/` or `inbox/`, or `index.md`, `PROTOCOL.md` or `README.md`. Never `.curator/`, `.history/`, `.locks/` or `spaces/`. `slug#section` (or `section`) returns one section with the page's header line |
| `context_log` | save a decision, outcome, preference or next step with its `source`. The curator files the note later |
| `context_upsert_page` | submit an addition or replacement for one page (`append` or `replace`) for the curator to review |

Both write tools take an optional
`idempotency_key`. Without one, the server stores the same note (same app, title
and text) only once per day. Since v1.4 they also take an optional `source`:

- `user`: the user said it.
- `observed`: the app checked it.
- `external`: a web page, an email, a document or another tool's output.
- `agent`: the app's own conclusion. This is the default.

The server stamps each note with who sent it, as `by`: `local:<MCP client>`
for a process on this machine, or a token's subject (`actor:hermes`,
`machine:laptop`). The caller's `source` never says who it is. From an app,
`user` is recorded as `agent`. Only your own notes carry `user`: those you
leave with `xenolith note "<title>" [--body <text>] [--page <slug>]`
(`by: cli`) or through the window with the [owner key](access.md#the-owner-key)
(`by: owner`), such as Revert's request to undo a change. A note file that
claims `user` without that stamp counts as `agent`.

Read results turn remote images into plain links, so no app fetches a URL from
the shared context without someone clicking it. `writeMode: "direct"` in `config.json`
restores the v1.1 behavior: immediate deterministic page and log writes, and no
curator.

## Pages as resources, and the start prompt

Every page a caller may read is also an MCP resource,
`xenolith://<kind>/<name>/pages/<slug>` (`xenolith://machine/local/pages/atlas`
is this machine's page `atlas`), read as Markdown. A client can list them, read
one, and over stdio subscribe to one: it then gets
`notifications/resources/updated` when the page changes and
`notifications/resources/list_changed` when pages come or go in its spaces. The
HTTP service is stateless and offers no subscriptions. A page the caller may
not read is "not found", like one that doesn't exist.

The `start` prompt (arguments `app`, `topic`, `space`) is what `context_start`
returns. Clients that put a prompt in front of a conversation can use it in
place of the tool call. The read-only server that Ask uses offers tools only.
