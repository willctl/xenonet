# Stale and conflicting facts

How the shared context keeps what is true now apart from what used to be true. Two rules shape it:

- **History is kept, and kept out of the way.** Nothing here deletes a fact. What is no longer true leaves the text that sessions work from, and stays one call away.
- **Nobody is asked.** No step waits for the person. What needs judgement is the curator's, what can be checked is code's, and every change is in the page's versions with Undo.

## The protocol

| Situation | What happens | Who |
| --- | --- | --- |
| A fact changed | It is changed in place, with a dated line under `## History` that has the old value. A plan whose old value would be nowhere is sent back once | curator, code |
| It is said on other pages too | The curator names what was replaced (`superseded`: old, new, what). Code finds every current page that still says the old text, and the curator goes through them, eight at a time (a *ripple*). It may correct the lines that say it and the summary, and nothing else | code finds, curator decides |
| Another page rests on it without saying it | With the replaced text the curator gives words that such a page would have (`also`: for a sold printer, "toner", "print queue"). Code searches for them, and the curator reads up to eight more pages, once, told that most need nothing. It may correct two lines a page, each in its place, and no summary, heading or History. Preference pages, pages with outside content and pages that are over are left out | code finds, curator decides |
| Something is only a hint, a guess or a trial | The fact stays. If the doubt is worth knowing, "(may have changed: why, date)" goes after it | curator |
| Sources disagree | Preferences, plans and decisions: what the person said. Code, machines and versions: the newest direct observation. An app's conclusion replaces neither. Between outside sources, both stay under "Contested", dated | curator |
| An old value turns up again | It comes back only if the note says the change was undone. An old notebook copied in changes nothing | curator |
| True for a while | Written with its dates. "until 2026-11-15" is shown as "(passed)" from the next day on, tidied or not | curator writes, code marks |
| A project ends, a system is retired | The page gets `ended` and `replaced_by`. It leaves the page list of a session's start, counts for a fifth in search unless the query names it or asks about the past, and says "nothing on it is current" when read | curator decides, code applies |
| Nobody has touched a page for 60 days | It says so when it is found or read. Quiet is not over: nothing is hidden for its age | code |
| A page stops changing | The daily cleanup looks at pages with a date that passed, then at the ones left alone the longest, ten a day in all, with what other pages and the log say about them | code picks, curator reviews |
| A page is read | Its History is folded to a line that says how to open it: `context_read("slug#history")` | code |

An app on the same machine that passes on what the person told it (`source: user`) changes preferences. Any other note may add to a preference page, not rewrite it. A safeguard such as "Ask before deleting" goes only by the person's own hand, in the window or the terminal: code sets aside any other change that drops, weakens or contradicts one (`safeguard.rs`). It goes by wording, so a safeguard put unusually rests on the curator's instructions.

Content from outside changes no preference, starts no ripple, ends no page, and doesn't count as evidence when a review asks whether something is over. It keeps that label when it comes from another machine.

## Why these

Measured with `scripts/stale-eval.mjs`: made-up shared contexts, most of them among 300 other pages, filed by the real curator (Claude Sonnet 5.6), then questions asked of fresh sessions that know only the memory. Two runs of each set, 2.3.0 against this.

| | 2.3.0 | This |
| --- | --- | --- |
| Pages flagged as still stating the old fact | 34 of 56 | 2 of 56, both right when read |
| Questions about now, right | 90 of 102 | 102 of 102 |
| Questions about the past, right | 16 of 16 | 16 of 16 |
| Traps: facts that must not change | 26 of 26 | 26 of 26 |
| Look-alikes left alone (another db-01, an old incident) | 6 of 6 | 6 of 6 |

The held-out set (30 of the 102 questions) was written after the protocol and not tuned on: 27 right before, 30 after. One fix did come after a first look at the main set: a preference the person gave an app was filed as unconfirmed.

Read the second row with care. In most of the twelve misses the session worked out the right answer and said that a page contradicted it. It could, because the change was in the last seven days of activity, which every session sees. Three answers were plainly wrong. The first row is the better measure: the page is what is left after that week.

**Pages that say it in other words.** Ten more cases (`words-*`; four are held out, written before the search was built) have pages such as "keep the tank at least half full" after the car became electric, among 28 others in plain English. Two runs each:

| | Without the search | With it |
| --- | --- | --- |
| Stale pages left, main | 12 of 18 | 0 of 18 |
| Stale pages left, held out | 4 of 8 | 0 of 8 |
| Look-alikes left alone, both | 42 of 42 | 42 of 42 |

"Without" is 2.4.0. An easier first version of these cases, with the old fact in the page's summary, left none stale: the curator reads every summary as it files. Searching for the change's own words, without the curator's, left 9 of 18. The questions don't tell the two apart (all right either way), since a session also sees last week's log. It costs one more model run for most replaced facts, about 7 seconds each (14 at most), and shows about five pages.

The sets are small, one model filed and answered, and the cases are ours. Zero wrongful changes in 26 traps still allows a true rate of about one in ten.

What published work adds (mostly 2026 preprints seen as excerpts, not opened):

- The most common failure is the update that is never made, not the wrong one ([HaluMem](https://github.com/MemTensor/HaluMem), read). Changes that break a fact stated elsewhere are missed most ([STALE](https://github.com/icedreamc/STALE), read).
- Old facts do harm even when labelled. In one study agents acted on revoked facts 42% of the time as bare text, 6% with a label, 1% with dates and the replacement, and not at all when they weren't returned ([excerpt](https://arxiv.org/abs/2609.08258)). Hence folding, not just labels.
- Retiring a fact that still holds costs more than keeping one too long ([excerpt](https://arxiv.org/abs/2611.17338)), and a yes-or-no gate retires many on a hint ([excerpt](https://arxiv.org/abs/2610.15710)). Hence "may have changed".

## Left out on purpose

- **Expiry and decay.** A fact nobody uses may be the one that matters once a year. Age is shown, never acted on alone.
- **Dates, confidence and sources on every line.** Only exceptions are marked. Everything else has its page's date, and the log and the notes have the rest.
- **A graph of what depends on what.** Finding the old text, and the words that went with it, found the pages in our cases, and needs nobody to maintain links.
- **Asking the person.** Approvals for this would be constant.

## Known gaps

- A page that says the old fact in other words, or rests on it, is found only by the words the curator thinks of, among the best eight. One it doesn't think of waits for its review, which may not see it either. In a large folder of similar pages eight may be too few: ours had 28 neighbours.
- Such a page's summary isn't corrected, and neither is a preference page or one with outside content.
- A term on more than 60 pages is taken for a common word, and none of them is corrected.
- Reviews by age take ten pages a day, so a folder of 300 quiet pages takes a month to go through once.
- With "Ask me first", ripples wait for an OK like other changes.
