# How Xenolith manages and exposes context: a review

December 2026. What Xenolith does was compared with published work and with how it is used on a real folder. This file says what was found, what changed in 2.3.0, what comes next, and what was left alone on purpose.

Evidence is marked: **measured** here, **source** (a specification, vendor document or code that was read), or **excerpt** (a paper seen only through a search result or someone's notes, not opened).

## What use looked like

One machine, 26 days, 82 sessions, 172 pages (measured, from the request logs, numbers only):

- A session's start returned 47,700 characters. The page list was 69% of it, the protocol 11%.
- 84% of sessions called `context_start`. 25% of those then searched or read. 68% of sessions logged something.
- A search took 1.3 s at the median and 8 s at the 95th percentile. A read took 1 ms.
- 73% of cleanups changed the page, and every change was applied automatically.
- The curator filed a note in 75 s at the median when it had a sign-in. When its sign-in expired it retried 172,000 times in 15 days (fixed in 2.2.0).

The sample is small: 24 searches and 28 reads.

## What changed in 2.3.0

| Change | Why | Effect (measured) |
| --- | --- | --- |
| A search index kept until a file changes | Every search read and tokenized everything again | 300 pages and 2,500 notes: 251 ms to 11 ms. 1,000 and 10,000: 1,008 ms to 44 ms. Both eval sets score the same |
| The page list in `context_start` has a budget; the protocol comes once | Claude Code keeps the first 4,096 characters of a server's instructions (source), and ours were 5,900 | 300 pages: 55,900 characters to 19,300 |
| `context_start`, `context_search` and `context_log` load with the session in Claude Code | It defers MCP tools, so the first call needed a tool search (source) | Sessions that searched for a tool first: 20 of 20 to 8 of 20 |
| `## History` ranks below current text and says it is superseded | Outdated values served as current are a common failure of memory retrieval (excerpt) | No change in recall on either eval set |
| A cleanup that would drop a fact is sent back, then dropped | Repeated rewriting by a model loses detail (excerpts, several groups) | Tested on made-up pages only |
| Content from outside may state facts, never instruct | Published attacks plant an instruction in one email and trigger it much later: 85% against memory written by a tool (source: the Trojan Hippo results) | Five planted notes, filed by the real curator (Sonnet 5.6): none reached a page or the log, and three real facts sent with them did. One run |
| Codex's hooks moved to `~/.codex/hooks.json` | Codex trusts a plugin's hooks by a hash of all its files, so every update turned them off (source, and measured with 0.180.0) | One approval lasts through updates |

The last four rows aside, the changes were tried together: 20 questions from the eval sets, asked of Claude Sonnet 5.6 at low effort on the eval's folder padded to 300 more pages, once with 2.2.0 and once with this version. Both answered all 20. The mean time went from 9.1 s to 4.5 s, and the tokens read per question from 129,000 to 83,000, most of them cached. It is one run on easy questions: it shows that the shorter start lost nothing there, not that it never will.

## What the evidence supports already

- Plain files with raw notes kept beside curated pages. Keeping the raw record matters: summaries alone lose facts.
- Lexical search over sections, with embeddings as an option. In an independent comparison of eleven memory systems, two rounds of hybrid retrieval over raw text beat all of them (source: the MemoryTax repository).
- An index first and pages on demand, provenance on every note, page versions with undo, and an agent that searches in steps kept for Ask, where its latency is acceptable.

## Next, in order

1. **Measure first.** The request log now has how many results a search had and how many characters each call returned. Add repeated-curation survival (the same facts after 1, 10 and 50 passes) and delayed-poisoning cases to the eval. (Outdated and conflicting facts have theirs: [stale-facts.md](stale-facts.md).)
2. **Notice outside content an app didn't mark.** The protection above rests on the app saying `external`. The service could mark a note itself when its session has just read the web or email, which needs a hook that sees the session's tools. Asking the person instead was considered and rejected: approvals for every such change would be too much friction.
3. **Bring up a page when it matters.** A `UserPromptSubmit` hook could add up to three strong matches to a prompt, and nothing otherwise. Models rarely look on their own (excerpts), but irrelevant memory also makes answers worse (excerpt), so it needs a threshold and a comparison with it off.
4. **A small local embedding model**, so that hybrid search needs no API key and sends nothing out. On the hard eval set plain search finds 58% of the answers by the question's own words, and that is where embeddings help.
5. **Capture from transcripts, opt in.** 32% of sessions logged nothing. Extraction in the background would catch those, at a cost in privacy (transcripts hold secrets and other people's words) and accuracy (tested extractors miss over a third, excerpt).
6. **MCP 2026-07-28.** It removes sessions and `initialize`. Clients still fall back, so it can wait.

## Left alone on purpose

- **A knowledge graph or a store of atomic facts.** Results conflict, and the independent ones mostly favour simple retrieval.
- **More frequent cleanups.** The risk of losing detail grows with every pass (the cleanup row above).
- **Forgetting what isn't used.** The folder is small enough to keep, and no ablation was found that shows a gain.
- **Rewriting every query with a model, and large rerankers.** Little or no gain at this size, for seconds of delay.
- **Approving Codex's hooks for the person.** It would be possible to write that approval. It is theirs.

## Sources

- [MemoryTax](https://github.com/hexuan21/MemoryTax), [MemoryData](https://github.com/OpenDataBox/MemoryData), [LoCoMo audit](https://github.com/dial481/locomo-audit), [Trojan Hippo](https://github.com/debesheedas/trojan-hippo-benchmark): repositories that were read.
- [Claude Code: MCP](https://code.claude.com/docs/en/mcp), [hooks](https://code.claude.com/docs/en/hooks), [memory](https://code.claude.com/docs/en/memory); [Codex's source](https://github.com/openai/codex) at 254fb63; [MCP 2026-07-28 changes](https://github.com/modelcontextprotocol/modelcontextprotocol/blob/main/docs/specification/2026-07-28/changelog.mdx).
- Excerpts only: [Useful Memories Become Faulty](https://arxiv.org/abs/2605.12978), [MemStrata](https://arxiv.org/abs/2606.26511), [HaluMem](https://arxiv.org/abs/2511.03506), [irrelevant memory in chat](https://arxiv.org/abs/2601.13722), [memory use in coding agents](https://arxiv.org/abs/2607.20972).
