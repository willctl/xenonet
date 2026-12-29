# Project memory for workers

Use automatic projects for trusted Claude Code and Codex sessions. For a separate worker account, [issue a project code](#give-a-subagent-project-access).

## Give workers automatic project access

For a trusted Claude Code or Codex client, choose **Settings → Connect an app →
Pair with automatic projects** once per client profile. This grants the parent
read and note access to machine memory and permission to manage all automatic
project spaces. A normal app or worker code cannot do that. Use
`xenolith remote connect https://memory.example/mcp` in a fresh profile.
Use the same profile for the plugin and its hooks. Plain `xenolith serve`
and `xenolith hook` recognize this pairing. Restart the app after pairing.

For a manual MCP registration, use `xenolith remote serve` from the working
directory of the repository. Claude Code also needs the plugin's PreToolUse
hook, or a command hook matching its Xenolith tools that runs
`xenolith remote hook role`. Codex supplies role information with the call.
These integrations require CLI versions that supply the relevant metadata.
Missing role evidence refuses access. Other MCP clients should use ordinary
app pairing. The service still checks a signed grant on each delegated call.

- The parent keeps personal memory. Use `space: "project:current"` for
  project searches and notes. Save a durable project decision there once.
  Personal notes stay private unless the parent deliberately copies them.
  Workers can also receive a [curator summary](#how-workers-learn-from-older-pages) of eligible history.
- Tell a worker its task and that it may search this project's memory.
  Workers can search and read on demand. They return findings to the parent
  and cannot save notes or select machine memory. Deeper workers use the
  same ceiling. A workspace without Git gives workers no access.
- The first project call resolves the local Git origin. HTTPS and SSH
  spellings of the same repository share a space. With no supported origin,
  linked worktrees share the canonical Git common directory on this device.
  Only a digest of the repository identifier is sent. A changed origin can
  select a different space on the next connection. The project key is a
  routing hint, not proof of repository ownership.
- The client obtains a ten-minute grant on first use and renews on demand
  within the parent pairing's lifetime. It releases grants on clean shutdown.
  Revoking the parent invalidates its workers. A crashed client leaves a
  grant valid until expiry or revocation.
- **Trust boundary.** Use automatic pairing only in trusted workspaces.
  A process with access to the parent account can change Git configuration,
  call the broker directly or read parent credentials. CLI role metadata and
  hook files do not isolate arbitrary shell commands. For untrusted code,
  use an isolated OS account or sandbox with only a project reader. Keep
  parent credentials, transcripts and other MCP channels out of that account.

**History → Sessions → Delegation overhead** groups tool activity by
conversation. It counts parent and worker calls, repeated searches in each
space and response characters. Setup covers project selection and grant
acquisition at the client. Server time covers tool work. Neither measures
model processing. Workers never submit their transcript for this report.

## Recover project history without copying personal notes

The running curator checks for page changes once a minute. It builds a
private index from the current machine library, including pages that predate
automatic projects. Project names need support from a GitHub, GitLab or
Bitbucket repository URL and a matching page or project component. The
longest matching name wins. Ambiguous forks, conflicting links, preferences,
outside material, explicitly private pages and ended pages stay out. Local
repositories without a matching origin can still use their own project notes.

- The parent can search earlier work with `context_search` and space
  `project:history`. This uses the parent's existing machine permission.
  Read the original page in `machine:local`. Keep these results private.
- Use `project:current` for facts intended for workers. Private source pages
  stay in the machine library. For automatic grants,
  project startup and empty overview searches can show a short list of
  recurring technologies. Each comes from a fixed vocabulary and needs two
  distinct page bodies. These topics describe history, not the current stack.
- Run `xenolith-service curator --project-history` for a read-only count.
  Add `--apply` to refresh immediately. Repeating an unchanged pass writes
  nothing. Deleting the private `project-history-v1.json` index loses no
  notes. It contains hashed references and topic labels, never transcripts.
  Search does not depend on a separate copy of a page.

## How workers learn from older pages

Every ten minutes the curator checks automatic project spaces with matching
history. It runs in the background. A new space can stay empty until that
check. Manual approvals or a paused curator suspend these summaries. To disable generation
and lookup, set `distill` to `"off"` inside the `curator` object in
`config.json` and restart the curator and service. This leaves direct project notes
and recurring topic labels available.

1. Xenolith checks the private index and the current page revisions.
   A dedicated component page can also qualify by citing the same
   code-formatted `owner/repository` repeatedly if an unambiguous repository
   URL elsewhere establishes the project.
2. It skips history, fenced code and marked sensitive sections. It keeps
   only words from a fixed vocabulary and masks unknown words. It sends
   this reduced evidence to the configured curator model.
3. The model proposes relationships such as "installer requires signing".
   Xenolith checks the vocabulary and the cited line. A second run of the
   same model reviews the evidence and can reject every proposal.
4. Xenolith stores the approved relationships in private service state.
   A worker can see up to three at startup or five on a matching unfiltered
   search with room for more results. No page copies enter the project.
   A changed or missing source withholds the summary pending a fresh check.

The models can misread evidence. A dependency or design choice can itself
be confidential. Mark sensitive pages with `visibility: private` in their
frontmatter. Keep sensitive details out of shared project notes. Use
[isolated credentials](#give-a-subagent-project-access) for untrusted workers.

Run `xenolith-service curator --distill` to preview changed projects after
refreshing the index. A preview can use the configured model account.
Add `--apply` to save the results. Unchanged input requires no model calls.

## Give a subagent project access

From **Settings → Connect a subagent**, choose an existing project and
create a worker code. Redeem it with the same `xenolith remote connect`
command in a separate profile. The grant lasts up to 24 hours. Give the
worker only `xenolith remote serve` with that profile. The worker can start,
search and read within the selected project, including its notes and history.
It cannot save notes or edit pages. Return findings to the parent, which
decides what to save. Revoke early with `xenolith token revoke <id>`.

The host launching the worker must isolate it from the parent's credentials,
local files, MCP connections and inherited conversation. A worker that
inherits the parent's connection has the parent's rights. Xenolith cannot
infer a safe boundary from an app name. For workers that should contribute
notes, use a separate manual append grant on a dedicated project.
