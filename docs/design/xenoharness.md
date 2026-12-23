# Xenoharness: one way to run agents, and a way to script them

A design for two things that belong together: one layer that runs agent programs (Claude Code, Codex, Grok Build and the next one) for both XenoNet and Xenolith, and an SDK that scripts what those agents do. Written 2026-12-23 from a survey of published work and codebases, a map of our own code, and a prototype. [Evidence](#evidence) says what was measured, by whom, and what was only read as an excerpt.

## In short

- **Build a thin layer over the vendors' own programs, not another agent loop.** Swapping one mature harness for another mostly changes cost. Vendors already ship sub-agents, scripted workflows, resume and messaging, each for its own sessions. What none of them does is work across vendors and machines, with a record of what was done. That part is ours.
- **`crates/xenonet-harness` holds what both products know about running an agent**, where today each has its own copy and the copies disagree. It starts with single isolated calls, which Xenolith makes all day.
- **The service gives every start a run**: an id, events and a result that can be read. Today a client gets a sentence back. Everything scripted depends on this.
- **Scripts are TypeScript, not a new language**, run by Node as clients of the service. Every call to a model and every act goes through a small set of verbs, recorded so a script can stop and go on where it was.
- **A script has a grant**, never more than whoever started it, and spends from a budget. Nothing asks for approval while it runs.

## What we have

`xenonet_adapter::Platform` is already most of a harness layer: it finds sessions, reads transcripts, connects hooks, resumes and accounts. Each platform is a crate in `adapters/`, and the core names none of them. It has no typed result for a call, no list of models, no typed failures, and its runner lives in the service's composition root. Xenolith can't use it, since it brings an async runtime and Xenolith's programs must stay small.

So Xenolith has its own, about 1,600 lines for Claude Code and Codex, and XenoNet has a third for its own model calls (`state/digest.rs`, `narrate.rs`). They have drifted:

| Where they disagree | What it does |
| --- | --- |
| Which variables a call runs with | Xenolith's Claude calls kept a gateway address or a cloud provider's switches, and XenoNet's `narrate` kept `OPENAI_API_KEY`. A call meant for the person's plan could be billed elsewhere. Fixed with this design |
| Where a program is looked for | One product can say Codex is missing while the other runs it, or the two run different versions against one sign-in |
| A call that hangs | Xenolith asked it to stop and then waited. XenoNet kills the group. Fixed with this design |
| Codex's feature switches | One list is kept twice, and Xenolith's way of passing it refuses a name that Codex drops |
| Codex's sign-in file | One comment says that Codex doesn't write through a hard link, and the other product makes one |
| Codex's `hooks.json` | Both products edit it, with separate code and no shared lock |

## The model

Five nouns and five verbs. Everything else people name in agent systems reduces to them, and what doesn't is ordinary code.

| Noun | What it is | In XenoNet today |
| --- | --- | --- |
| **Harness** | An agent program, what it can do here, and whether it is signed in | `Platform`, `App` |
| **Session** | A conversation with one, that can be continued | session, agent |
| **Run** | A piece of work with an id, events and a result: one turn, or a whole script | the engine's run, start receipt |
| **Grant** | Which acts are allowed, and how much may be spent | actor grant, scopes, limits |
| **Context** | What a session is given: instructions, skills, pages, with the version of each | instructions, Xenolith |

| Verb | What it does |
| --- | --- |
| `open` | Starts or continues a session on a harness |
| `ask` | One turn: a prompt in, a typed result or a typed failure out |
| `act` | One thing done to the world, by a name the grant lists |
| `wait` | Until an event: a run ends, a message comes, a time, a person |
| `narrow` | A smaller grant, for a part of the work |

| Concept | Reduces to |
| --- | --- |
| Agent, role | A session's settings: harness, model, context, grant |
| Provider, model | A setting of a session, from the harness's own list |
| Skill, memory, prompt | Context, with its version recorded |
| Tool, MCP server | An `act` the grant allows, or part of the harness |
| Hook | A check before a verb, or an event after one |
| Sub-agent | A session opened with a narrowed grant |
| Permission, budget | Grant |
| Trigger, schedule | An event that starts a run |
| Person in the loop | `wait` for their answer, never the default |
| Anything not deterministic | A verb. Its result is recorded, so going on doesn't redo it |
| Evaluation | A run over recorded inputs, and a check in code |

## The harness layer

Three layers, each useful without the next.

**1. `crates/xenonet-harness`, now.** A small synchronous library: find the program, tell whether it is signed in, build its environment, make one isolated call with a schema, classify what went wrong. Per program, one module. No async runtime, and nothing of XenoNet's but base crates, so Xenolith's hook stays small. Xenolith moves first, and XenoNet's own model calls (`digest`, `narrate`) follow.

**2. Sessions behind one interface, next.** `Ways` in the adapter crate becomes a driver, one per native protocol:

| Harness | Protocol | Why |
| --- | --- | --- |
| Claude Code | `stream-json` both ways | Steering and typed events. No npm adapter in between |
| Codex | app-server, headless `exec` until then | Steering that names its turn, typed errors, a schema per turn |
| Grok Build, Hermes and others | ACP, which `adapters/acp` has | The standard. It lacks result schemas and steering, so it is one driver and not the model |

```rust
pub trait Harness: Send + Sync {
    /// Installed version, sign-in, models, what it can do here. Starts no turn.
    fn probe(&self) -> Result<Probe, Failure>;
    fn open(&self, how: Open, cfg: SessionConfig) -> Result<Box<dyn Session>, Failure>;
}
pub trait Session: Send {
    /// Ok: written to the agent. `Event::Delivered` says that it took it.
    fn submit(&mut self, id: SubmissionId, input: Input) -> Result<(), Failure>;
    fn close(&mut self) -> Result<(), Failure>;
}
pub enum Input { Prompt(Prompt), Steer { turn: TurnId, text: String }, Interrupt { turn: TurnId } }
#[non_exhaustive]
pub enum Event {
    Opened { native: String, model: Option<String> },
    Delivered(SubmissionId),
    Text(String),
    Tool { id: String, name: String, state: ToolState },
    Usage(Usage),
    Limit { resets_at: Option<i64> },
    Ended(Outcome),            // exactly one for each turn
    Unknown { kind: String },  // counted, never dropped
}
/// Unverified isn't No: a live check decides, not a table.
pub enum Support { Native, Emulated, No, Unverified }
/// Whether a failed submission reached the agent. An ambiguous one is never sent again by itself.
pub enum Delivery { No, Yes, Ambiguous }
```

**3. Starts give a run, in the service.** `start` answers with a run id at once. `run` events go to whoever started it, on the stream that actors already have, numbered so a client can catch up. `GET /api/runs/{id}` gives its state, typed result, usage and the checks that were run. The sentence in the inbox stays for people and agents.

### Rules

1. **Native protocols, and no pretending.** What a harness can't do is said. Terminal output is never scraped for meaning: projects that did ended with thousands of lines and patterns that match the agent's own words.
2. **The record is ours, the loop is theirs.** After a restart, look at the sessions and the files, then go on.
3. **One writer for each working folder.** Others read and review.
4. **Done is a check that ran**, with its output kept. A model saying so is a claim.
5. **Contain, don't ask.** Sandbox and grant, decided before the start.
6. **Every part says which weakness of the model it is for**, and can be turned off. Try without it when a new model comes, and delete it when nothing gets worse.
7. **No self-improving harness yet.** At one person's volume a gain can't be told from noise. Record model, harness version, tokens and outcome for every run now, so that it can be asked later.

### What it replaces, and what stays

| Goes, over time | Stays where it is |
| --- | --- |
| Xenolith's finders, environments, runners and failure rules for both programs | Consent, budgets, routing and process checks in the engine: these decide authority |
| `digest.rs` and `narrate.rs`'s own way to call Codex | Cells and sandbox records: security code tied to Adytum |
| Two sets of fake programs for tests | Transcript readers: heavy, and only XenoNet needs them |
| `Ways` as loose function pointers | The curator's and Ask's prompts and plans: that is the product |

It can't contend with what exists because of what it leaves out: it holds no state, starts nothing by itself, and writes no configuration. Whoever calls it decides, as now.

## Scripts

### The form

**TypeScript, as a library and not a language.** Models write it well because they have seen so much of it. On languages that they haven't seen, the best models in the studies we found got between 0 and 33% right. Grok Build began with an embedded language of its own choice and moved to JavaScript, and most invented agent languages we looked at are stale or on their second syntax.

**As a client, not inside the service.** Node 22 runs TypeScript as it is, so there is nothing to build or embed, and scripts get a debugger and packages. Goal 6 wants surfaces outside the core, and a script is one. The case for embedding a small engine (QuickJS is about 1 MB) is that a run could go on without Node and could be kept from the network and the disk. That is worth it once scripts from others run here. It changes no script, since they only see the verbs.

```ts
export const meta = {
  name: 'cross-fix',
  grant: { harnesses: ['claude-code', 'codex'], acts: ['exec'], edits: true, tokens: 800_000 },
};
const Review = t.object({ findings: t.array(t.string()) });

export default async function (x, { task, cwd }) {
  const coder = x.open('claude-code', { cwd, grant: { edits: true } });
  const critic = x.open('codex', { cwd });
  await coder.ask(task);
  for (let round = 1; round <= 3; round++) {
    const test = await x.act('exec', { cwd, command: ['npm', 'test'] });
    const { findings } = await critic.ask('Review the diff.', { returns: Review });
    if (test.code === 0 && !findings.length) return { status: 'ready' };
    await coder.ask(`Fix: ${JSON.stringify({ findings, test })}`);
  }
  return { status: 'stuck' };
}
```

### Going on after a stop

Each verb writes what was asked and what came back to the run's journal. Started again, the script runs from the top and gets the recorded answers until it reaches new ground. So:

- A changed script or prompt is an error that names the call, not a quiet mix of two runs.
- An `ask` that was cut off may run again. An `act` runs again only with a key that makes that safe, and otherwise stops and says so.
- Time and chance come from the run (`x.now()`, `x.random()`).
- Recorded answers don't bring files back: a run records the commit it worked from.

### Authority

A script runs as an actor, with a Biscuit token as actors have today, or as the person when they start it themselves. `meta.grant` asks and never gives: what it gets is the smaller of that and what its starter holds. `narrow` can only take away. What was granted belongs to the run, not to the script, so a run that ran out can be given more. Limits are kept by the service, and they are reserved before work fans out, since parallel sessions would each pass a check made afterwards.

What a model says is information. A script may branch on it, and can do no more than its grant either way. Text from outside is marked, as in Xenolith.

An agent may write a script, and may start one within its own grant once the service can narrow grants for sessions. Until then the person or an actor starts them, since a script holding an actor's token must not be a way around what is refused under an agent.

## The prototype

`sdk/` has the verbs, the journal, grants, a Claude Code driver, an untested Codex one and a fake, in about 900 lines with no packages. It keeps its own journal in `.tmp/xeno-runs/` and doesn't talk to the service yet.

| Tried with real models | Result |
| --- | --- |
| Seven typed diagnoses side by side, killed after four | Went on with the other three. The 4,900 tokens already spent weren't spent again |
| Fix, test and review, killed after the fix | Went on with the review alone, for 550 tokens |
| Ten scripts that fresh sessions (Sonnet and Haiku) wrote from the README alone | Nine ran as they were. The tenth left out a field, which is now optional. All ten resumed exactly, seven passed strict type checks |

The tests stop a script after every call in turn and go on, with the same result and no call made twice.

What it taught, which the design above has to answer before the service takes this over:

1. **A library can't enforce a grant.** The script runs with the person's rights and can import `fs`. The limits hold it to its word. Real ones need the service to do the acts and to run a script from anyone else in a sandboxed process of its own.
2. **`exec` empties the list of acts of meaning.** An act needs limits of its own: which commands, which folders.
3. **Tokens are a poor budget.** The same script cost 15,000 and then 8,500, by what the vendor had cached. Count cost where a harness reports it, and tokens with cached ones listed apart where it doesn't.
4. **A budget must grow without changing the script.** The grant is part of the script that a run is pinned to, so one that ran out can't be given more. What is granted belongs to the run.
5. **Order can't be guessed when branches do their own waiting.** A plain `Promise.all` over branches that read files gave a false "the script changed" every time. `x.all` names the branches and never did.
6. **Going on doesn't restore files.** A fix that was cut off runs again over its own half-made edits. A run has to record the commit, and start such a call from a clean one.

## Order of work

1. **`xenonet-harness` with single calls**, used by Xenolith. Built with this design: a `Program` trait, a module each for Claude Code and Codex, and Xenolith's curator and Ask on it. It fixed three of the disagreements above for Xenolith: who pays, a call that hangs, and a model that no program here runs.
2. **Runs in the service**: id, numbered events, result, usage. After [PR 150](https://github.com/willctl/xenonet/pull/150), which changes the same files.
3. **`digest` and `narrate` on the crate.** Who pays for them is fixed already. They need an answer without a schema, and a thread of their own, since they run on tokio.
4. **The SDK on the service** in place of its own journal and drivers. Types generated from `schemas/`, which first needs typed requests in `xenonet-api`.
5. **Drivers for sessions**: Claude Code `stream-json`, then Codex's app-server, with ACP behind the same interface. Each with recorded transcripts as tests and a live check of what it can do.
6. **Triggers**: scripts that start on an event or a time.

Each step is useful if the next never comes.

## Decided here, to be overruled

| Question | Answer | Because |
| --- | --- | --- |
| May Xenolith use the crate? | Yes, it is a library ([direction](direction.md), question 11) | It knows vendors' programs but isn't the app or an adapter |
| Is a workflow a new noun? | No: a run that has runs under it | One less thing to keep in step |
| What of intents? | An intent says what is wanted, a run is an attempt at it | Both exist already |
| Who goes on with a script whose machine is off? | That machine, when it is back | Intents are never reassigned either |
| What may a harness crate be called by the core? | Names stay in the crate's modules, and the layering check covers it | Goal 6 |

## Alignment check

- **Goal:** 6 and 7 (a new platform is one module against one interface), 1 (results across machines), 8 (vendors' protocols, ACP, TypeScript).
- **Intent to outcome:** a run is what an intent's work can be checked by.
- **One-of-anything:** no. A run names its machine and its harness.
- **Authority:** unchanged. A script gets at most its starter's grant, checked by the service.
- **Polling:** run events are pushed.
- **Vendor knowledge:** in `xenonet-harness`'s modules and `adapters/`, never in the core.
- **Existing library:** `agent-client-protocol` for ACP (Apache-2.0), inside its adapter, since its Rust interface changes often. The third-party Claude and Codex crates are pinned to every release of those programs, so we read the few messages we need ourselves and tolerate the rest.
- **How we know:** the same tests against fakes and recorded streams for every driver. For scripts: stop after every call and go on, with the same result and no call made twice.

## Evidence

Opened and read, unless marked. *Excerpt* means a search result's text only: check it before leaning on it.

- **Swapping mature harnesses mostly changes cost.** Claude Code and mini-SWE-agent within 5 points on 447 tasks, cost up to 3 times apart ([excerpt](https://arxiv.org/abs/2610.04433v1)). A weak harness is worth fixing: 52.8 to 66.5 with the model fixed (vendor's claim, [excerpt](https://blog.langchain.com/improving-deep-agents-with-harness-engineering)).
- **More agents are not simply better.** They helped research by 90% at 15 times the tokens of a chat ([Anthropic](https://www.anthropic.com/engineering/multi-agent-research-system)), and hurt sequential work by 39 to 70% ([excerpt](https://arxiv.org/html/2512.08296)).
- **Review by another vendor's model can help or hurt.** Claude reviewing Codex: 72 to 90%. Codex reviewing Claude: 91 to 83% ([excerpt](https://arxiv.org/html/2607.21656v1)). So a review is a claim to check with a test.
- **Parts outlive their use.** Anthropic dropped context resets and sprint contracts as models improved ([post](https://www.anthropic.com/engineering/harness-design-long-running-apps)).
- **Approval prompts are clicked through**, about 93% of the time, and sandboxing cut them by 84% ([post](https://www.anthropic.com/research/how-we-contain-claude)).
- **Self-improving harnesses** gained 1 to 6 points where they were built, less elsewhere ([Meta-Harness, excerpt](https://arxiv.org/abs/2603.28052), [RRSI](https://raw.githubusercontent.com/google-research/rrsi/main/README.md)).
- **Models write unfamiliar languages badly**: 12% right over 18 of them ([excerpt](https://arxiv.org/abs/2611.05168)), and at best 25% in three tries, 33% with a compiler's help, in one made for agents ([excerpt](https://arxiv.org/abs/2611.13183)).
- **Code read for the interface:** Vercel's AI SDK harness 2.0, Omnigent, Harbor, the ACP schema, Codex's app-server schema, OpenHands' ACP agent, vibe-kanban. For scripts: [Claude Code's workflows](https://code.claude.com/docs/en/workflows.md), [Grok Build's](https://raw.githubusercontent.com/xai-org/grok-build/main/crates/codegen/xai-workflow/src/engine.rs), Restate, Vercel Workflow, Pydantic AI, LangGraph, [gh-aw](https://raw.githubusercontent.com/github/gh-aw/main/docs/src/content/docs/reference/frontmatter.md), BAML, Gas Town, OpenProse.
- **Not looked at:** Temporal, Inngest, Dagger, goose, Mastra, statechart libraries, in any depth.
