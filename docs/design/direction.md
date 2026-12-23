# Direction: from the prototype to the system

Status: analysis and target shape, last updated 2026-12-23. Written for the goals in
[goals.md](goals.md). Phases 1 to 6 of the order of work are done. No
release has been cut since; cutting it is Will's step, with the others
phase 6 lists. "Where the code stands" is the measure taken before phase
1, with the rows phases 3 and 6 answered stated as they stand; the order
of work says what each phase changed. Will decides the open questions at the end
as each phase reaches them; a question decided "as recommended" took the
recommendation by Will's standing word, and stays on his review list.

## Where the code stands

Measured against the goals on 2026-11-08, from a read of the crates, the
schemas and the design docs. Sizes are lines of Rust under `crates/*/src`.

### What already serves the goals

- **The frame crypto and the roster chain** (`crates/xenonet-net`, with
  the chain in `crates/xenonet-log`). Ed25519 signatures over a head that
  binds the sealed body; X25519 + HKDF + ChaCha20-Poly1305 sealing per
  recipient; a hash-chained roster with signer rules; one-time tickets with HMAC proofs both ways;
  replay windows; a gateway that relays and can neither read nor forge.
  Known answers in `test/fixtures/net/` and about fifty tests. The seam to the
  engine (`xenonet_model::ops::{Net, Sink}`) is small and typed. This is
  the one part of the core that is close to standalone.
- **Three services in one process** as the network's test harness
  (`crates/xenonet-service/tests/net_*.rs`), and 23 fuzz targets.
- **Lenient vendor readers with drift records** (`crates/xenonet-schema`,
  `crates/xenonet-sources`): vendor data is read against versioned
  schemas, differences are kept as shapes, never values.
- **The app registry** (`apps.json`, 27 apps) with capabilities per app,
  and the doctor.
- **The owner's controls**: admitting, widening and publishing are refused
  from under an agent, and admitting and widening take the person's
  presence; XenoNet keeps a token's revocation id, never the token;
  secrets never enter an agent's context.
- **One authorization** (`crates/xenonet-id`, `-log`, `-authz`, `-keys`):
  person and network chains, presence blocks, one actor grant, and one
  decision at the receiver ([authorization.md](authorization.md)).

### Where it falls short

| Goal | Finding |
|---|---|
| 1 Collaboration across machines | Built for messages, claims, presence, handoffs, starts and permissions. Each relies on one gateway per network and one network per host (`crates/xenonet-net/src/files.rs`). Remote maps and transcripts reach only a window host. |
| 2 Many-to-many | Not there. No person, organization or team entity: an org is text inside an identity id, a GitHub org is an ordinary identity with `role: owner`. `actor:you` is one constant across every host. One projects folder, one shared context, one network per host. Project ids are lowercased absolute paths; session ids are vendor ids; nothing XenoNet mints is referable across machines except `repo:<remote>`. Sessions, projects and identity links are recomputed from vendor files on every refresh, not stored. |
| 3 Secure by construction | Four principals (machine, agent, actor, person) decided by one function at the receiver, on its own copies of the person's and the network's chains ([authorization.md](authorization.md)). Every actor holds one Biscuit grant; the person is a device signature, with presence for what widens; every local route takes a credential and has one row in one rules table. Still short: off a Mac the person's device key is a file, and the machine signing key and the host key can be used by any program of the account; revocation is held where it's made, not yet in store order; tokens name machines and networks, not projects or agents. |
| 4 Performance | Polling throughout: transcripts every 8 s, observers every 3 to 5 s, presence every 2 s, inbox and channels by long-poll. `Engine::agents()` dedupes in O(n²) and runs on every send, peers call and presence tick. |
| 5 Distributed and scalable | Presence is one sealed frame per host per tick, so O(hosts² × agents); by the frame cap of 64 KiB, a full presence with detail would be refused at roughly 50 to 100 agents per host, and 20 hosts would exhaust the 600 frames/min bucket (both inferred from the limits, not measured). One gateway, single SQLite, no failover by design, moved by hand. |
| 6 Modular | The engine is a line-by-line port of JS: cores call each other through `Calls::call(path, method, args)` with string names and JS-shaped values (`crates/xenonet-engine/src/peer.rs`), so there are no typed boundaries between engine, store, policy, delivery and actors. `xenonet-base` holds the vendor registry, the Hermes plugin, pricing and 2.8k lines of Node emulation, and every crate depends on it. Five leaf crates depend on `xenonet-app` for JS shims. `connect.rs` (1,775 lines of Claude, Codex and Grok config writing) lives inside the messaging engine. `"claude"` and `"codex"` appear in over a hundred Rust files. The `cli` crate depends on 19 crates, `wire-app` on 15. |
| 7 Seamless setup | Only Claude Code, Codex and Grok Build have `connect`; Codex still needs `/hooks` trust by hand, Hermes a config edit and a token file, Cursor a checkout and a hand-edited hooks file. The Mac app is unsigned (Open Anyway every version, no auto-update), Windows too. The plugin hard-codes port 47840 and breaks on Windows. The doctor's 33 checks are hand-listed, not derived from the registry. |
| 8 Reuse | Adopted: iroh 1.x, Biscuit (biscuit-auth 7, for every actor's grant and Xenolith's), MCP on rmcp at the 2026-07-28 revision beside the 2025 handshake, A2A 1.0 on `a2a-lf`, inbound and outbound, and ACP (`agent-client-protocol`), which starts and drives Grok Build and Hermes. The wire format, the chains and delivery are XenoNet's own, and Xenolith's sync runs on them. |
| 9 Verified | The authorization rules have an exhaustive decision matrix, property tests and compile-fail tests; there are 23 fuzz targets. No model and no simulation: nothing checks the chains, the tickets, the outbox or the claims under reordering, loss or crashes. |
| 10 Xenolith follows | Xenolith is a separate workspace in the same repo that takes XenoNet's libraries by path, never its app. Its spaces are chains bound to `spc_` ids, its grants are Biscuits decided by `xenonet-authz`, and it syncs over `xenolith/sync/2` on xenonet-net, on its own endpoint or XenoNet's forward. Binding a space to its project's id is in the chain's rules but not offered at the window yet, so the map ties spaces by name. |

### Dead weight

- About 50k lines of JS under `core/`, `server/`, `cli/` and `mcp/` ship in
  the Desktop package and are run only as the test contract through 206
  twin modules in `crates/xenonet-node`. New readers are written twice.
- Electron runs a second installer and updater in JS
  (`core/components/*.js`), and Rust embeds `launcher.cjs`.
- Schemas are written in zod in JS and generated into `schemas/`; Rust
  validates `serde_json::Value` against them at runtime and has no derived
  types. Changing a schema needs the Node toolchain.

## How the target shape was chosen

Three architects designed the core independently from the same grounding
and goals, each from a different premise: every fact as an entry in a
signed per-owner log ([candidate A](direction/candidate-a-signed-logs.md));
an authority graph of Zanzibar-style tuples plus typed streams
([candidate B](direction/candidate-b-authority-graph.md)); subtract the
dead weight first, then reshape what remains
([candidate C](direction/candidate-c-subtract-first.md)). A fourth model
judged them against the goals. The research behind the reuse decisions is
in [survey-protocols.md](direction/survey-protocols.md) and
[survey-formal-methods.md](direction/survey-formal-methods.md).

The three agreed on more than they differed: iroh as the transport with
the gateway dissolved into roles; Biscuit tokens checked by the receiver;
one adapter trait with vendor code in leaf crates; MCP, ACP and A2A at the
edges; presence as a live stream, never stored; deleting the JS contract,
the string-dispatched engine and the SSH prototype; Quint, turmoil,
proptest and Kani for verification. They differed on the primitive. C is
the base, because it is the plan one owner can run with coding agents:
every phase ships, the deletions have sizes, and the transport overlaps
for one release. From A it takes the type-level guarantee that a message
can never become authority, causal revocation with a freshness rule, and
"the envelope is the entry". From B it takes the human-presence block, the
per-kind order and retention table, and Alloy for the relation schema. An
independent review of the synthesis then found four blocking problems (a
replayable presence block, a machine key that could not be both iroh's
endpoint key and hardware-backed, no chain policy table, and a phase 3
that contradicted the wire) and eleven smaller ones; all are folded in.

## The target shape

### One paragraph

XenoNet's core is eight typed crates around two signed, replicated
structures. **Chains** are quorum-signed membership logs, generalized from
today's roster: one each for a person (their device keys), an org, a
network, a project and a shared-context space. **Feeds** are each
machine's gapless, sequenced log of signed operations: messages, receipts,
claims, task events. One authorization crate decides every incoming
operation at the receiver, from a Biscuit token checked against facts the
chains provide. One transport carries everything: iroh QUIC between
machines, with any number of relays and mailboxes and no central gateway.
Platforms plug in behind one trait. The console, CLI, MCP servers and A2A
are clients of one typed local API. Sessions stay derived from vendor
files, pushed by watchers into an index. Everything XenoNet itself
authors is stored, signed and owned by a key.

### What Will has fixed

These hold for every phase and every design below:

- **Intent to outcome.** Actors, people and bots, take an intent to an
  outcome through hosts (where work runs), identities (whose account it
  runs as) and running sessions (the agents doing it), each within what
  they are allowed ([goals.md](goals.md)).
- **One grant for every actor.** Local actors, bots and cloud assistants
  hold the same kind of grant: read and act scopes over hosts, identities
  and sessions. Issuing or widening one takes the person's presence
  ([Authorization](#authorization)).
- **Delegation networks.** Delegation is a standing grant the person
  signs over a set of their machines: an intent made on any of them can be
  worked by provider sessions on any of the others it names.
- **No backwards compatibility.** Old networks, entries, tokens and state
  files are refused or ignored; machines are set up again from scratch
  ([Order of work](#order-of-work)).
- **A prototype's process.** Small commits on `main`, local checks, CI as a
  backstop, releases at a phase's end ([Order of work](#order-of-work)).
- **Xenolith takes the libraries, never the app** ([Xenolith](#xenolith)).

### Crates

```
xenonet-id*       keys, typed signatures, sealing (kept from frame.rs), tickets, HLC, did:key
xenonet-log*      chains (Chain<P: Policy>) and feeds (per-author sequence); Entry<Unverified> → Entry<Verified>
xenonet-authz*    "may P do A on R under this token, given these facts?"; Information<T>; Authorized
xenonet-net*      membership-gated push transport on iroh; defines Admission (an implementation brings its own, usually xenonet-log); relays, mailboxes, join
xenonet-model*    ids, entities, relations, ops, the action vocabulary; no IO; schemas from schemars
xenonet-adapter*  the Platform trait, typed registry, drift, tailing and watching
xenonet-engine    coordination rules; defines Store and Transport, depends on neither implementation
xenonet-store     one SQLite per machine, single writer
xenonet-api       the typed local protocol; the only crate surfaces import
xenonet-service   composition root; no logic
xenonet-keys      the platform keys behind id's Signer and Vault (Secure Enclave, TPM, Windows Hello, polkit)
xenonet-http      the local HTTP and SSE routes; imports xenonet-api alone
xenonet-door      the local door's decisions; xenonet-saved: what XenoNet saves for you
surfaces          xenonet-cli, xenonet-mcp, xenonet-console and the A2A edge, crates under crates/
adapters/         claude-code, codex, grok-build, hermes, opencode, …, and the generic acp, a2a, mcp-catalog; git
xenonet-doctor    runs every Check the crates and adapters expose
* usable alone by another project
```

No core crate has more than three internal dependencies. CI fails when a
core crate depends on a surface crate or contains a registry id literal.

### Domain model

- **Principals** have a key, or a machine that vouches for them: a
  person (root key kept offline, device keys on each machine), a machine
  (one XenoNet service, one OS user on one host), an actor (its own key),
  an agent (a harness session, `AgentId` minted on first sight, vouched
  for by its machine with an `Attestation` of how it was checked).
- **Groups** are chains, so membership is many-to-many by construction:
  org, network, project, space. A `Subject` of a role can be a person, a
  machine, an actor, an org or a network, which gives Zanzibar's usersets
  ("members of org O may read space S") in one entry. Every chain entry
  carries the authority it was made under (a Biscuit, or a device
  signature with a presence block), and each chain kind has a policy that
  says who may extend it:

  | Chain | Who signs an entry | Notes |
  |---|---|---|
  | Person | Adding or removing a device: the root key, or two existing devices each with a presence block. Revoking: any one device with presence. | The root is used rarely; losing every device means the root or the recovery kit |
  | Network | Adding a member or mailbox: one admin device with presence. Adding or removing an admin, adding relays, widening settings: the founder or two admin devices, with presence where it widens. Removing a member: one admin device. A member's own rekey: itself, with presence. | The roster's rules ([network.md](network.md#the-network-chain)), with "window host" read as "admin device" |
  | Org | Adding a member: one admin. Adding or removing an admin: two admins, or the owner. | Orgs are an entry kind; the first cut builds none (question 5) |
  | Project | Sharing: one owner or maintainer device with presence. Merging two chains: an owner of each. | Readers and contributors cannot share |
  | Space | Sharing or moving the curator: the space's owner (the owner of the entity it is about). | Exactly one curator at a time |

  The table is the default for Will to confirm (question 1 below); the
  `Policy` trait holds it in one place per chain kind.
- **Projects** are minted ids, never paths. A repo with a remote founded
  as (owner, repo key) gets the same id on all of one person's machines
  without them talking; anything else gets a random id and joins by
  `Share` or `Merge`. Two persons who both found a project for one repo
  get two ids and merge them, so with orgs `Merge` is the common path, not
  the exception. A project has many checkouts; a machine holds many.
  Claims are (project, relative path).
- **Accounts** (vendor sign-ins) link to persons by inference or by a
  person-signed statement. The inference, which reads the vendors' own
  files, lives in the adapters; the core holds only the signed statement.
- **Sessions** are derived from vendor files and indexed incrementally;
  the `AgentId` to vendor-id mapping is stored, so ids are stable. A
  session XenoNet starts itself (over ACP or a headless run) gets its
  `AgentId` from the adapter that started it, mapped to the vendor id when
  a transcript appears.
- **Coordination** ops are `Send`, `Receipt`, `Claim`, `Release`, `Task`
  events (handoff, start, permission question, sharing A2A's task states)
  and `Answer`. Every op travels as one signed object: the envelope is the
  feed entry, so there is one signature and one sequence number per op.
  A feed's sequence is `(author, incarnation, n)`: the incarnation is
  persisted with fsync and bumped when a machine is restored from a
  backup or reinstalled, so a restored machine writes at once from a new
  incarnation instead of silently colliding with its old entries, and
  peers freeze an author only on a fork within one incarnation.
- **Presence** is a stream of deltas with a snapshot on connect, never
  queued or stored.

Each stream kind declares its order and retention:

| Kind | Scope | Order | Retention |
|---|---|---|---|
| Message, Receipt | thread | per author | kept, 7 days |
| Claim, Release | project | add-wins set | kept until expiry |
| Task events, Answer | run | per author | kept until the task ends, then 7 days |
| Chain entries | group | hash chain | forever |
| Presence | machine | last writer wins | live, while the connection is up and 30 s after |
| Chain entries of a space | space | hash chain | forever |
| Context notes and pages | space | per author | kept, with texts apart so a forget drops them; history on the curator |
| Map, published services | machine | stream | live |

### Protocols

[network.md](network.md) has each of these as built.

- **Transport:** one iroh 1.x endpoint per machine, keyed by its
  transport key (`host.key`), whose Ed25519 half is its endpoint id; the
  machine signing key signs everything a receiver keeps
  ([The machine key](#the-machine-key)). ALPNs `xenonet/link/2`,
  `xenonet/join/2`, `xenonet/svc/2`, and another program's carried by
  `forward(alpn)` (Xenolith's `xenolith/sync/2`). A machine in several
  networks keeps one endpoint and one connection per peer; each record
  names its network and `Admission` checks membership.
- **Roles, not a gateway:** a **relay** is an iroh-relay the network's
  chain lists (the person's own, or n0's, named as n0's; never a default);
  a **mailbox** is a member the chain names that keeps sealed envelopes for
  away members, 10,000 or 50 MB per recipient for a week; a **holder** is
  any member that applied an author's kept entries; a **front door** is a
  surface (the actor gateway's MCP over HTTP, A2A) on one machine behind a
  tunnel the person chooses, or none. A mailbox sees envelope heads (who,
  to whom, kind, size, time) and can drop or delay them, so it signs a
  batched `Held` receipt under its machine signing key, and withholding
  shows as held, not delivered. Sealed envelopes have no forward secrecy:
  a transport key taken later opens what a mailbox still holds, so the
  quotas keep a week at most and acts carrying presence never rest there.
- **Finding each other:** chains give keys; addresses come from signed
  address records exchanged on link/2, mDNS on the LAN when the person
  turns it on, the address a person gives at a join, or the relay. DNS and
  pkarr are off. A Tailscale or WireGuard address is just another address.
- **Envelope:** a line head, tag `xenonet-net/2`, for routing only: the
  network, the entry's id, kind, author, recipient, place, time, class
  (live, kept or loose), sealed and the body hash, bound by the sealing
  and checked against the signed feed entry inside. The body is a feed
  entry with its JSON body, whose schema comes from the Rust types. CBOR
  with COSE_Sign1 is an open question (below), not a change now.
- **Joining:** an admin's window opens a ticket and shows a non-secret
  invite (the network id, the inviter's endpoint id, at most one relay and
  a ticket id) and a separate code. The joiner dials the inviter by the key
  in the invite, so the channel is already authenticated, and HMAC proofs
  over the code go both ways, the joiner's first; a password-authenticated
  exchange would add nothing while the invite carries the key. The inviter
  must be online, and five wrong codes retire its ticket. It appends to
  the chain, and the joiner verifies the chain from its genesis. A second
  network is the same command.
- **Delivery:** kept entries gapless per (author, network), loose ones
  each once by id; at-least-once on the wire, exactly once into the store,
  with gaps filled from the author or any member holding the feed, one
  holder at a time. Into an agent's context: at-least-once with the id
  visible, acked when the turn that showed it ends. No global order; the
  HLC orders for display, `reply_to` gives causality.
- **Edges:** MCP (rmcp 3, the 2026-07-28 revision beside the 2025
  handshake) is how agents and actors reach the engine; the tools keep
  their names, and what XenoNet adds sits under the `dev.xenonet/`
  extension. ACP (`agent-client-protocol`) lives in one generic adapter
  that starts, drives and relays prompts for every platform that speaks
  it. A2A 1.0 (a2aproject's a2a-rs, as `a2a-lf`) is inbound at the front
  door and outbound to agents registered by their card.

### Authorization

Phase 3 built this; [authorization.md](authorization.md) says how it
works in full, and this is the shape it holds to.

- **Every incoming act is decided at the receiver** by one function:
  `decide(token, request, ground, presence)` → `Allow | Hold | Refuse`.
  The sender's check is a courtesy, and a sender's word on its own
  strength is never read. Local surfaces present a credential: the API
  credential each start writes to an owner-only file, the window's key, or
  an actor's own token; one rules table names who may call each route.
  That keeps other users and stray programs out, but not an agent on the
  same OS account, which can read the file. So reads that matter
  (transcripts, search, the engine's state, other machines' state) need
  the window, the caller's own terminal or a session whose process passes
  the check, and an actor reads through its grant.
- **Authority is a Biscuit v6 token,** one kind for every actor: its
  grant, rooted at a key each service start makes in memory and the
  machine signing key certifies for a year. It names the actor, its
  machine, its network and its rights, and a receiver-side row keyed by
  its revocation id holds its scopes (sessions, projects, what it may
  Allow, and room for identities and intents). The agent's attestation
  (`HarnessSigned`, `ProcessChecked`, `Unchecked`) is part of the request:
  policy refuses `start`, an Allow and claims on other machines from an
  `Unchecked` agent. To come: tokens a person issues rooted at their
  device keys, a group's admin keys as third-party blocks, and agent
  tokens of 24 hours under the person's standing grant, each narrowed to
  one agent, once phase 4 stores agent and project ids.
- **A human is proven** by a device signature over the act, and, for what
  widens, a presence block made after an OS user-presence check. On macOS
  the check is Touch ID with no passphrase fallback, so a computer-use
  agent on the same account cannot pass it. Windows uses Windows Hello,
  PIN included, and Linux polkit or a passphrase; an agent that can type
  could pass those, so both are marked weaker, in the device's chain entry
  and in each decision on it (the doctor doesn't show it yet). The block
  signs the purpose, the hash of the one act it approves, a nonce and the
  time; the receiver accepts it once, and refuses it after 60 seconds. It cannot be lifted off one act and put on
  another, and it stands for the act signature, so the person is asked
  once. The person alone founds, admits, widens, revokes devices and
  answers permission prompts with an Allow, unless their delegation or an
  actor's allow scope covers the prompt. A Deny narrows, so it needs no
  presence. A hardware key's tap for the widest acts is to come.
- **Delegation** is an entry in the person's chain: a standing grant to a
  set of their devices, naming the work (starts, answers), the kinds of
  prompt, its limits and its end. It covers work only when it names both
  the device that runs it and the device it came from.
- **Revocation** takes effect on a machine the moment that machine holds
  it: an actor's grant in that machine's revoked table, a device in the
  person's chain. In phase 4, with feeds, a revoked proof becomes
  ineffective for every entry the machine had not already stored, by the
  receiver's own store order, never the entry's clock, which the author
  asserts and could backdate. For `start`, `answer`, `admit`, `widen` and
  `publish` on another machine's behalf, the verifier must have synced
  governance within ten minutes or it holds; a machine acting on its own
  runs is exempt, so a laptop on a plane still answers its own prompts.
- **"Information, never authorization" is in the types.** The authorizer's
  inputs are a closed struct built from header, token and chain facts,
  with no field for text; `Information<T>` converts to nothing;
  `Authorized` has no public constructor; the framing an adapter shows a
  session cannot be dropped. Compile-fail tests keep it so.

### The machine key

All three candidates rooted every agent's authority in the machine key.
The agents run as the same OS user with a shell, so any session can read a
key file or run the binary a keychain trusts, and sign as any agent on the
machine. Presence checks guard the person's key; nothing guards the
machine's. iroh needs the raw Ed25519 secret of the endpoint key for its
QUIC handshake, so that key can never be hardware-backed. So a machine has
two keys: a **transport key** in a file (`host.key`: QUIC authentication
and the X25519 key envelopes are sealed to), and a **machine signing key**
behind the `Signer` trait, which signs network chain entries, feed
entries, address records and mailbox receipts and certifies token
roots. The machine's chain entry binds the two, and a `rekey` entry,
signed by the machine signing key with the person's presence, replaces a
stolen transport key without removing the machine. By Will's decision
the signing key is hardware-backed and non-exportable where the platform
has a secure element: on macOS it's in the Secure Enclave, on Windows in
the TPM (NCrypt's Platform Crypto Provider, in the key store of the
account the service runs as); on Linux, and where the hardware is
missing, it's a file, and the key says where it lives (`KeyHome`, the
machine's own claim, so decisions call it asserted). A key made in
hardware is never replaced: one that can't be opened at start is a doctor
error, and a file key is made only where no key was made in hardware.
The signing key has no rekey (`rekey` replaces the transport key), so
moving it means rejoining. Any program of the
account can still ask the Secure Enclave or the TPM to sign, so the
property is "can't be copied off the machine", and a service running as
its own OS user is the hardening that completes it (question 2 below).

### Adapters and surfaces

A platform is one crate implementing `Platform`: `watch` (push events
from files, sockets and hooks; the core never polls a vendor),
`reconcile`, `decode_hook`, `checks`, and optional `deliver`, `start` and
`connect`. `connect` returns the config edits it would make; the service
applies them after the person agrees. The doctor's rows, `connect` and the
capability list derive from the registry entry plus the adapter. What
moves out of the core: `connect.rs`, `toml.rs`, the delivery ways,
the vendor branches of `procs.rs` and `verify.rs`, hook decoding and the
readers. The Hermes, Grok Bot and Muse observers are out already
(`adapters/hermes`, `adapters/grok-bot`, `adapters/muse`, each an
`Observer` over `xenonet_adapter::observe`'s typed host; the engine runs
their looks and answers their host).

Surfaces import `xenonet-api` only: a typed request and response protocol
with a pushed event stream over a Unix socket or named pipe, every
connection authenticated. Console-only state (layout, themes, demo,
Spotify) moves out of the core into the console.

### Xenolith

Xenolith stays a separate program that depends on XenoNet's libraries
and never on the app: `xenonet-id`, `-log`, `-authz` and `-net`, the
base crates `-model`, `-os` and `-text`, and `xenonet-keys`, which
`-net` brings. It never takes the service, the surfaces or the
adapters (decided by Will on 2026-11-11: "Libraries OK, never app"). It
runs fully on its own, on its own iroh endpoint, and uses a running
XenoNet only through an optional forward. A space is a chain bound to a
real entity (project, person, org, actor, machine) instead of a free-text
name. The space policy allows exactly one curator machine, which makes
today's home-and-satellite rule unrepresentable to break, and
`MoveCurator` is the signed handover. Notes are per-author feeds; pages
are the curator's feed of versions, so no CRDT is needed while pages have
one writer. Grants are Biscuit tokens; pairing is an invite flow; sync is
its own ALPN, `xenolith/sync/2`. Xenolith's copies of the private-file,
X25519 and token code go.

## Reuse decisions

| Need | Decision | Why |
|---|---|---|
| Transport, NAT traversal, relays, discovery | Adopt iroh 1.x; relays are iroh-relay, the person's own or n0's, never a default | Dial by the Ed25519 key we already have; 1.x wire is stable; public relays are rate-limited with end-of-life dates |
| Tokens, delegation, offline checks | Adopt biscuit-auth 7 | Public-key verifiable offline, attenuation only narrows, Datalog policy; UCAN crates are not 1.0 |
| Relationship model | Borrow Zanzibar tuples and usersets; skip OpenFGA and SpiceDB servers | They need an always-on authority; a chain replica does the same offline |
| Agents reaching XenoNet | Keep MCP, move to the 2026-07-28 revision on rmcp 3; one extension namespace | Already in use; stateless handles and per-message versions fit |
| Starting and driving sessions | Adopt ACP in one generic adapter | Grok Build, Hermes and the Claude Code adapter speak it; vendor code stays only for what ACP lacks |
| Cross-vendor agent tasks | Keep A2A 1.0 at the front door via a2a-rs | The one LF-governed agent protocol with an official Rust SDK; request-shaped, so never the internal bus |
| Shared context pages | Single-writer feeds now; Automerge (samod) only if pages gain several writers | Authority inside a CRDT is unsolved (Keyhive is pre-alpha) |
| Schemas | serde types with schemars; delete zod | One source of truth, in the language that ships |
| Wire format | Keep the fuzzed line head and JSON body, versioned; CBOR/COSE open | A format change now buys no property; revisit for outside interop |
| Identity rendering | did:key, implemented in a few lines | Maps onto whichever agent-identity registry wins (A2A cards, ANS, SLIM) |
| Skip | libp2p, NATS, Matrix, Nostr, Zenoh, Willow-rs, SPIFFE, Tailscale-rs, Cap'n Proto RPC, AG-UI, MLS | Heavier, 0.x, needs a daemon, archived, or ties to one person's setup |

## Order of work

Each phase ships with the service working, and deletes before it adds.
Nothing starts until Will answers the open questions that gate it.

The rewrite is worked for speed, not ceremony (Will, 2026-11-08). Only
Will uses XenoNet, so there is no one to protect with a review queue.
Work lands on `main` directly, in small Conventional Commits, not as a
stream of pull requests; a pull request is for a change Will wants to
read before it lands, and nothing else. Checks run locally and before
the commit: `cargo test --workspace`, `npm test`, the console tools, and
the lab (`scripts/lab/`) for anything that spans machines, with each
cell running the build under test. CI runs after the push as a backstop;
no one waits for it, and what it finds is fixed in the next commit.
Releases are cut at the end of a phase, or when Will wants the installed
XenoNet on a new build, not per change; between releases the installed
service runs a local build.

There is no backwards compatibility in the rewrite (Will, 2026-11-10):
no migration or compatibility path for networks, chain entries, tokens or
state files made by an earlier build. Old data is refused or ignored.
Machines are set up again from scratch after a phase lands, which is
Will's step on desk and tower.

1. **The JS world goes. Done (2026-11-08).** The JS core and its napi
   twins are gone: `core/`, `server/`, the JS `cli/` and `mcp/`,
   `crates/xenonet-node` with `parity.json`, the twin tests and the scripts
   that ran them. Golden files recorded from the JS replace the twins as
   the contract: the MCP servers' answers
   (`crates/xenonet-mcp/tests/golden/`), 42 HTTP routes and 60 command
   cases over a made-up home (`crates/xenonet-cli/tests/golden/`), the map's
   golden world (`crates/xenonet-state/tests/golden/`), and the network's
   known answers (`test/fixtures/net/`). The modules the page and Desktop
   import moved to `src/shared/` and `electron/lib/`. Desktop installs and
   updates its components through the binary (`xenonet components`, over
   `crates/xenonet-components`), and `launcher.cjs` lives in that crate.
   Left for later: the
   routes and help texts where the JS and the Rust already differed
   weren't frozen (the commit that froze them lists them).
2. **A typed core, no more string dispatch. Done (2026-11-09).** The
   data model is `xenonet-model`: typed ids, every document as a serde
   type, the operations' kinds and the action vocabulary; `schemas/` is
   written from its types, and its types enforce the bounds the schemas
   declare when untrusted input is read. `xenonet-adapter` holds the
   registry and the `Platform` trait; each platform is a crate in
   `adapters/` (Claude Code, Codex, Grok Build, OpenCode, Cursor, Gemini
   CLI, Copilot CLI, Hermes Agent, Grok Bot, Muse) with its process rules,
   ways in, connect, readers, observers and doctor checks, and
   `xenonet-platforms` installs them at the binary's start. `Calls`,
   `Arg`, `peer.rs`, `world.rs`, the JS emulation and the runtime schema
   checker are gone: every collaborator is a typed trait. The engine keeps
   a session index in place of the rebuild per call. The three `wire-*`
   crates and the `base` and `app` grab-bags are gone too, their code in
   `xenonet-text`, `xenonet-os`, `xenonet-api`, `xenonet-demo`,
   `xenonet-console`, the composition root's runtime, `xenonet-state`'s
   runtime and the domain crates, with the composition root in the
   service. No core crate
   depends on a surface or an adapter crate or names a platform, and
   `npm run lint:rust` fails if one does (`scripts/rust-layers.mjs`).
   Left for later: the core traits in `xenonet-api` still pass JSON (typed
   requests come with the local protocol); the "no core crate has more
   than three internal dependencies" and "surfaces import only
   `xenonet-api`" rules wait for phase 3; the session index takes the map
   and the store's contacts by push but still reads the live tailer and
   the actors' list on each call; the per-app line views stay in
   `xenonet-sources` as types the adapters name by format; and the Pi
   integration's session reading is in the root's `compose::integrations`,
   not an adapter.
3. **One authorization. Done (2026-11-11).** Four crates hold it, each
   usable alone ([authorization.md](authorization.md)). `xenonet-id` has
   keys and signatures bound to their purpose, the `Signer` and `Vault`
   traits, and presence blocks taken once within a minute. `xenonet-log`
   has `Chain<P: Policy>` with two policies: the network's chain
   (`xenonet-roster/2`, the roster with an owner, each machine's device and
   signing key, a `settings` op, and presence on every admit and widening)
   and the person's chain of device keys and delegations
   (`xenonet-person/1`). `xenonet-authz` has `decide`, its closed `Request`,
   `Ground`, Biscuit tokens with their machine-certified roots,
   `Information<T>` and the compile-fail tests, an exhaustive decision
   matrix and property tests. `xenonet-keys` has the platform keys: the
   Secure Enclave with Touch ID on a Mac, Windows Hello, polkit or a
   passphrase on Linux, each but the Mac marked weaker, and fakes for every
   instance but the installed and `dev` ones. Every act from another
   machine is decided at the receiver, on its own copies of the chains: the
   message body is `network/message/v2` with the act's authority, and
   `network/operator/v2` carries only answers. Every actor holds one grant,
   local actors, bots and cloud assistants alike, with its scopes in rows
   the receiver keeps; an Allow, and issuing or widening a grant or a
   delegation, take the person's presence, and a Deny takes none.
   Delegation is an entry in the person's chain naming a set of their
   devices; a lost machine's device is revoked from the window, with
   presence, and every machine then refuses what it signs. Publishing a
   service is the person's `publish` act, with presence for that
   publication. The local API takes a credential on every route, with one
   rules table. Text from another machine or an actor is
   `Information<T>` where it comes in, in the root's runtime. The frame head stays `xenonet-net/1` and its kinds stay closed.
   Deleted: `reach.rs`, `operator.rs`'s acts but answers, the node's widen
   and operator nonces, `attest.rs`'s strength ladder and the model's
   `Strength` and `CheckedBy`; actor tokens as hashes, the capability
   column and `Actors::can`, delivery.json's grants, the token file's
   format check, the assistant's hashed credentials, its HMAC page cursors
   and `xenonet_assistant_`; the four route guards (`yours`,
   `from_window`, `from_you`, `window_only`); the network v1 bodies; and
   `network.json`'s upgrade step. Networks, identities and grants made by
   an earlier build are made again. Left for later: copying the root key
   to other devices, so a machine other than the root's can pair one, and
   the recovery phrase; an actor's Allow on another machine than its own; a
   nonce in the device's signature over start and message acts; reading
   the person chain's token revocations at the receiver; hardware keys
   for the widest acts, and the
   service as its own OS user; `Information<T>` inside the engine's own
   crate, which would need it in `xenonet-model`; typed requests in
   `xenonet-api` (its core traits still pass JSON); the composition
   crates' ceilings lowered ([rust-core.md](rust-core.md)); and project- and agent-scoped tokens and
   store-order revocation, which come with phase 4's stored ids and feeds.
4. **Many-to-many ids, one store. Done (2026-11-11).** Add feeds and stored ids (project,
   agent, org, space) with checkouts as rows; claims become (project,
   relative path) with a one-time mapping; consolidate the dozen state
   files into one SQLite; adapters push from watchers and the rescan
   becomes reconciliation. One id system at a time, cut over once. Still
   one network per machine on the old transport, so the ids of this phase
   name that one network, and feeds give exactly-once dedupe and
   per-author order but fill gaps only through the gateway's sequence and
   the engine's resend; fetching a missing range from any holder arrives
   with the transport. This order (ids and store before transport) keeps
   the widest data change on the wire that already works, and lets the
   transport phase change one thing. Intents come with the stored ids:
   an intent the person makes on one of their devices can be worked by
   provider sessions on any device their delegation grant names (question
   4), so delegation spans the person's machines, not one machine.
   Landed: one store, `xenonet.sqlite` (`xenonet-store`); feeds on the
   wire as `network/message/v3`; watchers in place of polling, with
   kqueue for followed transcripts on macOS; projects and checkouts as
   rows, confirmed at the window, with a linked worktree joining once its
   main checkout is confirmed and shares its git common dir; agents as
   `agt_` ids; claims as (project, path); the cloud assistant reading the
   store's project ids; and intents (`network/intent/v1`): the person makes
   one at the window naming a machine, a project and a delegation, the
   machine works it in a confirmed checkout and reports start, notes and
   done, and a cancel from any of the person's machines stops it.
   Deleted: state.json's types and schemas, and the assistant's own place
   ids. Left for later: a way to set which intents an actor may report on
   (the store and the check are built); and ending intents from a compact
   entry, which the intent's `until` covers meanwhile.
5. **The transport. Done (2026-11-12).** A network's machines reach each
   other on iroh alone, with no gateway ([network.md](network.md)).
   Landed: iroh 1.4.1 from `Builder::empty()` (no n0 defaults, no port
   mapping, no 0-RTT), the `Dial` trait and its `Mesh`, and `Admission`
   checked at the endpoint's hooks, each protocol's accept and the mesh,
   with turmoil's simulated dial for the tests; the `xenonet-net/2`
   envelope with a routing-only head, sealed per recipient, the act's
   authority sealed beside its entry; the network chain signed by the
   machine signing key, with `relays`, `mailboxes` and `rekey` ops and
   signed address records; the HLC, clamped five minutes ahead, with skew
   dropping only live data; `xenonet/link/2` (hello, Want/Ack, kept, loose
   and live streams, the chain itself, the person's acts); fetching a gap
   from any holder, one at a time, members only; mailboxes with batched
   Held receipts; presence as a snapshot and deltas, valid while
   connected; load to window hosts as live envelopes; several networks per
   machine, each shown only the projects shared into it, and grants that
   name their network; `xenonet/join/2` with invites and codes;
   self-hosted relays with the person's own CA and doctor rows per relay;
   `xenonet/svc/2` for services and the window's reads of other machines
   under a per-launch window key the person's device certifies; intents
   for any machine the delegation names, given out once by the arbiter the
   intent names; retention and compaction in the feed; the engine's
   `Store` trait; `formal/delivery.qnt`; three-service tests on iroh over
   loopback (`net`, `net_engine`, `net_map`, `net_svc`, `net_many`); and
   the transport lab, with three real iroh-relays. Deleted: the gateway
   (`gateway.rs`, `gwstore.rs` and `gateway.sqlite`, the HTTP link and its
   long poll, signed requests, `network/frame/v1` and its kinds, the
   outbox and per-host queues, the clock offset, the gateway ticket and
   join route, `/net/v1`, the LAN door, `xenonet net gateway`, `--lan`);
   the remote map's relay (`RelaySink`,
   relay frames, the hub, the merge and the snapshot cache,
   `network/relay/v1`, `host/hello/v1`); the `@host:` qualified ids, for
   `agt_` ids on every machine; the 2 s presence tick. Left for later: installing `relay-ca.pem` and setting a relay's token
   from XenoNet; the lazy dial past 50 machines; the engine in several
   networks (it takes the first as its own); the chain's inert `gateway`
   op; and collisions and MCP servers' details across machines. The HLC's
   three Kani proofs hold, and run in CI's `kani` job.
6. **Xenolith and the edges. Done (2026-11-12).** Xenolith takes the
   libraries, never the app, and syncs its spaces on them; the edges speak
   ACP, A2A 1.0 and MCP 2026-07-28 ([rust-core.md](rust-core.md),
   [network.md](network.md#forwardalpn), [authorization.md](authorization.md),
   [Xenolith's sync design](../../xenolith/docs/sync-design.md)).
   Landed in XenoNet: spaces (`SpaceId`, `EntityRef`, xenonet-log's
   `xenolith-space/1` policy, with sequenced and side entries, curator
   epochs and the lowest-id rule for takes, `formal/space.qnt`), the
   space marker signed by Xenolith's context key, and `Resource::Space`
   with the ctx acts in `decide`; grant schemas (`Schema::XENONET`,
   `Schema::XENOLITH`) with the optional `key(id)` and `forward(alpn)`
   facts; link/2, join/2 and holders generic over `Admission`, groups and
   `JoinTarget`; `forward(alpn)`, with the forwardable ALPNs registered by
   the root (only `xenolith/sync/2`), one actor per ALPN, members only,
   the connection's keying material in each header, and revocation ending
   it; Xenolith's grant collected over the owner-only socket and approved
   at the window (Network settings › Shared context), and its space
   entries signed there (`space_sign`: Make it yours, Share into a
   network, Stop sharing), with a project's narrowed sharing told to
   Xenolith; the map tying a project space by `prj_` only for a signed
   marker its owner signed; the generic ACP client (`xenonet-acp`, on
   `agent-client-protocol` 5.2 without its process feature: no fs or
   terminal for the agent, never `allow_always`), which starts Hermes and
   Grok Build; A2A inbound on `a2a-lf` and outbound A2A actors
   (`adapters/a2a`, `Act::Delegate`, the card pinned by hash, https only,
   private addresses refused unless allowed, the bearer never shown); MCP
   2026-07-28 beside the 2025 handshake, with the channel over
   `subscriptions/listen`; the MCP and console surfaces on `xenonet-api`
   alone, with the doctor tool running `xenonet doctor --json` when the
   service is down; the Windows TPM signing key; and Xenolith in the VM
   lab, with the cutover's rehearsal. Landed in Xenolith (2.0): path
   dependencies on the libraries, held to them by the layering check and
   the lockfile check (`scripts/xenolith-lock.mjs`); `xenolith` and
   `xenolith-service` as separate programs, so the hook and the tray
   reach no tokio or iroh; its context, transport and owner signing keys;
   a chain per space, decisions through `xenonet-authz` and grants as
   Biscuits; the upgrade gate (`xenolith upgrade`, `--run`, `--undo`,
   `xenolith doctor`); `xenolith/sync/2` on its own endpoint, with notes
   to the curator alone, texts by hash and forget, page epochs and the
   copy's edits as proposals; `xenolith/join/1`; members holding the
   curator's feed; and shared mode over the forward. Deleted:
   `xenonet-runtime`, `xenonet-assistant` and `xenonet-integrations`, their
   code in `xenonet-saved`, `xenonet-door`, `xenonet-actors`' `assistant`,
   `adapters/mcp-catalog` and the root's `compose::runtime`,
   `compose::assistant` and `compose::integrations`; Xenolith's pairing,
   `/sync/v1`, its curl client, peer tokens, `xenolith_<hex>` tokens and
   their hash table, the satellite mode and its once-a-minute pass, and
   `x25519-dalek`; Xenolith's svc publication path and its credential
   header; and the hand-written A2A types.
   The release is XenoNet 0.7.2 and Xenolith 2.0.1 (the v0.7.0 and
   v0.7.1 tags have no release). Left for later, by what the phase 6 review asked:
   - Spaces: driving the code from `space.qnt`'s traces with
     quint-connect; a superseded curator handing its unfiled inbox to the
     new one, and a test of two takes in a partition with both filing;
     the curator's snapshot of the live pages, and a forget that redacts
     members' `.history/`; a `rekey` of a member's endpoint; a stored feed
     incarnation checked after a restore; binding a space to its
     project's id at the window, with machine and actor owners checked
     when one binds.
   - join/1 and the endpoint: a list to confirm before following, and the
     relay and mDNS questions at `xenolith invite`; invites and joins in
     a window; open invites kept across a restart.
   - Shared mode: the Windows named pipe (so tower syncs by invite for
     now); per-remote limits on forwarded connections; revocations and
     project ids over the socket, and chains pushed on change; Xenolith
     taking XenoNet actor grants with ctx rights, so an actor holds one
     grant for both; one presence for a batch of moves to the person, one
     Touch ID rather than two per share or move on a Mac, and spaces
     founded with the person as owner; XenoNet appending the narrowing
     unshare itself; a turned-down ask that stays turned down after
     Xenolith restarts.
   - ACP: the XenoNet MCP server named in `session/new`; delegated
     Allows for ACP asks; modes as ACP modes; Hermes as a session on the
     map; an ACP test through the router and the HTTP API (the service's
     ACP side has one, with a fake agent); and Grok Build's headless start,
     its fallback and the start for a mode, kept until a probe of its ACP
     mode runs signed in.
   - A2A: its tenant; an outbound agent's wait for a sign-in counted in
     `/api/summary`, so in the tray and `xenonet status`; and a card whose
     interface is on another, private host refused at the preview, not at
     the first call.
   - Release: the release workflow running the lockfile check.
   - The e2e suite under load: in about one full run in six on a busy
     Mac, `projects.test.js` misses its 8 s window because the map's
     background refresh (`refresh_now` in `xenonet-state`'s runtime)
     sometimes takes 2 to 7 s, and a project rule that lands just after
     one waits for it. A rule's own refresh takes under a second. Each
     phase is timed now: a refresh of a second or more leaves a
     `state.slow` line in the service's log, and `/api/health`'s `map`
     block has the last breakdown and the slowest. The likeliest cause,
     from reading the code, was restarting the file watcher inside a
     refresh, which now happens beside it. A `state.slow` line from a busy
     Mac will say whether that was it.
     `refusals.test.js` failed once in six full runs the same way, with
     no cause found. The Desktop restart test (`components.test.js`)
     fails in some full runs on its page's 30 s wait and passes alone.
   - Xenolith's tray test on hosted macOS runners: the first `--selftest`
     after the service starts reads `/status` past the tray's 4 s timeout
     ("os error 35") in about half the release runs, and passes on a
     rerun and on this Mac. What holds `/status` back there isn't found
     yet.
   - From the plan's list after phase 6: gossip fan-out when iroh-gossip
     is 1.0; per-network endpoint keys; an embedded relay; the service as
     its own OS user; Xenolith's MCP on 2026-07-28; Ask from another
     machine, run on the curator; Xenolith's owner decisions on
     `xenonet-keys`; the org chain and sharing between persons;
     `MergeSpace`; CBOR/COSE if an outside party needs it; hardware-key
     taps for the widest acts; A2A over gRPC; and `xenonet-state` below
     its ceiling of 7, now tagged phase 7.

   **Will's steps after phase 6:** what needs his presence, his sign-ins,
   his machines or his say on a release, and the checks before the
   cutover.
   1. Review what phase 6 decided as recommended (questions 6 and 12 to
      14, below) and overturn any of it.
   2. Done: XenoNet 0.7.2 and Xenolith 2.0.1 are released, and desk's
      Xenolith is on 2.0.1 with `xenolith upgrade --run` done (no file
      changed but the two space markers; backups in
      `~/Xenolith-backup-2026-11-13-cold`, with the 1.10.0 archive).
      desk's Desktop, Service and Tools stay on 0.6.6 until step 5.
   3. On desk, `grok login`, then `cargo run -p xenonet-acp --example
      probe` for Grok Build, before its headless start is deleted.
   4. On tower, the TPM check: `XENONET_REQUIRE_TPM=1 npm run cargo --
      test -p xenonet-keys -- --nocapture` passes both TPM tests; after
      installing and setting up, `xenonet doctor`'s `network.signing` is
      ok and names the service's account; note how long a signature takes
      (over 20 ms means batching feed entries); after a restart and a
      reboot the key id and the machine's identity are the same;
      optionally, another account or a deleted key is refused, with no new
      key made.
   5. Set both machines up again on the new build, since nothing carries
      over: back up, update the app, its tools and its service, and
      `xenonet service install`; found the person (Touch ID) and offer a
      second device or the recovery phrase; `xenonet net create`, choosing
      the relays and answering mDNS; join tower by invite and add it as
      the person's device; set what each network sees; make the
      delegation grant again and set tower to Delegated; issue the
      actors' grants again (Grok Bot's gateway token, the Hermes plugin's
      token); connect Claude Code and Codex again from the window
      (`/hooks` once in Codex).
   6. The lab's checks on desk (`npm run lab -- check`, on macOS 26.5
      with Lima 2.1.2): each VM's own checks, `xenolith-rehearsal` and
      `lan-udp` pass. The VMs reach each other on Lima's `user-v2`
      network, which carries no multicast between guests, so the
      multicast and mDNS checks need `socket_vmnet` (root) and say
      `owner`. `xenolith-join`, `xenolith-notes` and `xenolith-offline`
      time out: the packets arrive both ways, and the join stalls after
      the curator accepts it; the cause isn't found yet
      ([the lab's README](../../scripts/lab/README.md)).
   7. Xenolith on tower: desk's Xenolith never paired with it, so
      nothing waits in a 1.x queue. Install 2.0.1 there
      ([From 1.x to 2.0](../../xenolith/README.md#from-1x-to-20) if it
      runs 1.x), make UDP 47851 on desk reachable (or set `sync.relays`),
      run `xenolith invite` on desk and the printed `xenolith join` on
      tower within ten minutes, checking the owner and genesis hashes,
      then `xenolith sync status` on both. To take desk back to 1.x:
      `xenolith upgrade --undo` while 2.0 is still installed, then stop
      it, restore the config and state folders, and reinstall 1.10.0.
   8. On a Mac in the network, shared mode: in Network settings › Shared
      context, Allow "Xenolith asks to sync over the network" with the
      networks ticked (Touch ID), then for each space Make it yours and
      Share into each network (Touch ID each). tower stays on the
      invite until the named pipe is built.
   9. Check: a session on tower sees desk's pages in `context_start`, a
      note left on tower is filed by desk's curator, and `xenonet
      doctor` and `xenolith status` are clean on both.

### Daily use

After phase 6, the work is a person's real week on XenoNet
([daily-use.md](daily-use.md)). Built on `feat/daily-use`:

- the shared engine test harness with two networks, and the lab's VMs
  reaching each other on Lima's `user-v2`;
- an identity guard: a project's rule names its git identity, push
  account and app accounts, warns by default or refuses, with an opt-in
  pre-push hook ([identities](../guide/identities.md));
- networks that reach only what they're shown, decided at the receiver
  before the sender is checked, with what leaves held to the same sharing;
- work on a machine the person doesn't own, which needed no new product
  code, only tests and the guide;
- confined starts: one level on the signed start (off, vendor, cell), the
  app's own sandbox for every start that isn't the person's, the sign-in
  on a descriptor rather than in an environment, and the person's own cell
  start running Claude Code once in a prepared cell, its change shown as a
  diff and written into her folder only when she applies it
  ([sandbox](../guide/sandbox.md), [confinement](confinement.md));
- several accounts per app: folders the person names, in the window or with
  `xenonet folders`, each read as its own root from the moment it's named
  and no more once it's taken away, and a start placed in the folder whose
  account the rule names, for every turn;
- release watch: the registry records the version each reader was last
  checked against, and the doctor warns when a newer one is installed;
- T3 Code on the map: its Claude Code sessions are marked, and a session in
  any linked git worktree is in its main checkout's project
  ([daily use](daily-use.md)).

Confined Codex and Claude Code runs have been seen blocked in real runs on
macOS. Not yet seen: either on Linux, and Codex under T3 Code.

### The December pass

An audit of the whole tree by many agents in December 2026, and what it
found built in lanes and merged as one change. What it settled:

- **Between machines.** The store's turn is the first lock taken
  everywhere, and what an entry sends goes once its transaction is
  committed, so machines that send to each other can't lock up
  ([network.md](network.md), "Applying"). A message with no receipt goes
  again when its machine connects. Every machine names the same claim as
  the one that stands, a renewed claim keeps its place, and one counts only
  while its agent is at work. A long feed compacts in parts, a gap is
  filled to its end, and a machine restored from a backup writes its feed
  again and keeps its open claims and offers. One whose addresses change
  tells the members it's connected to. A handoff offer is taken only from
  the machine whose agent made it, and what a stop kept from the network
  goes on a later tick.
- **Checked by simulation.** The node code that ships runs in the
  simulator: three to five nodes through partitions, restarts, restores,
  compactions and lost mail, on seeds a failure can be run again from
  (`XENONET_SIM_SEED`). It found three delivery bugs, fixed here. Random
  scripts hold the SQLite feeds to the in-memory ones.
- **Mail.** A message is taken once however many hooks ask, and counts as
  seen only if whoever asked was still there for the answer.
- **Runs and intents.** After a restart XenoNet watches the runs that still
  go, ends the records of the rest and cleans up cells cut short. An intent
  a machine can't start yet waits there and says why; a cancel or a report
  that comes before its intent is decided when the intent comes.
- **The map.** A root that can't be read keeps its projects and holds up no
  other root; a refresh doesn't wait for the file watcher, nor more than
  5 s for one app's sessions; Claude Code's workflow agents are read like
  other subagents.
- **The window.** It keeps its place through a service restart, hears of
  the network as it changes, patches its panels in place, and its panels
  take the keyboard and give it back.
- **Edges.** An A2A delegation is followed until it stops or its agent is
  removed, and picked up again after a lost stream or a restart. The Actors
  panel adds, shows and removes the A2A agents XenoNet calls, and one that
  asks for a sign-in is in Needs you, its words marked as its own. A failed
  webhook is called again while messages wait. Listeners outlast running
  out of file handles.
- **Who may act.** A request in a session's name is held to the app's
  process on Linux and Windows as on macOS (only macOS checks the
  signature too), actors register and hold tokens only out of an agent's
  reach there, and an actor's token opens only the routes that list actors.
- **Setup.** Linux x64 installs with one command from the first release
  after 0.8.7. The command refuses a flag it doesn't have, `disconnect`
  takes app names and checks what stayed, `connect` goes into every folder
  named for an app, and the doctor is one run whether the service is up or
  not.

Left, found on the way:

- a terminal the control channel opens counts as the person's, so an agent
  can type a yours-only command there (Will's decision, question 15);
- off macOS a program is known by its name, not its signer, and the
  window's key isn't tied to a process;
- other machines don't hear why an intent waits; how a run that outlived a
  restart ended isn't known; a cell left by an interrupted `cells prepare`
  isn't cleaned up;
- A2A messages that answer none of an agent's tasks carry no envelope until
  the store's schema next changes;
- a cancel, a make, a report or a session's accept of another machine's
  handoff is kept a moment before it's sent, so a stop between the two
  loses the entry. A lost cancel matters most: the machine at work keeps
  going, and a second cancel is refused;
- a restored machine that writes before it meets a member that holds its
  lost entries can still fork its feed, which the person unfreezes;
- a backup that held none of a machine's own entries ends the lost ones
  only at its next compaction, and an actor whose machine was restored
  under a new agent id isn't shown on the others until the old row goes.

### The integrations wave

On 2026-12-23 everything XenoNet integrates with was checked against the
real thing, or as near to it as could be reached without an account, and
brought to its newest version. What came of it:

- **A record for each.** `integrations/<id>/` holds 40: the version
  verified, the parts XenoNet depends on with the files that use them, a
  snapshot of each part, and what couldn't be checked. All but Adytum and
  Claude desktop have a probe that reads the snapshots again from the
  published program, package or docs. Tests hold the parsers and settings
  to them. [Keeping the integrations correct](../guide/integration-upkeep.md)
  has the table.
- **What had moved.** Most adapters had something to fix: Claude Code's
  failed and woken turns, Codex's subagents and forks, Grok Build's token
  counts and config file, Hermes 1.0's plugin and mail, Copilot CLI's and
  Gemini CLI's edits, OpenCode's questions, A2A agents built on the
  official SDKs, and ACP agents' asks.
- **Versions.** Rust 1.100.1, iroh 1.7, biscuit-auth 7, rmcp 3.17, Electron
  45 and the other dependencies are at their newest. rusqlite waits for
  Adytum, which takes the same one.
- **Less coupling.** One version type, one way to ask an app for its
  version, one place for each app's folder, and prices as dated data. The
  layering check now refuses a vendor's address in a core crate, but for a
  few it lists.
- **Upkeep.** One command lists, probes and takes versions, and a weekly
  workflow keeps one issue of what moved. A version waits three days before
  it's taken.

Left:

- nothing here ran signed in to a vendor, on macOS or on Windows; each
  record says what to check there;
- the wait came after the versions did. Seven dependencies had been out for
  less than three days when they were taken: agent-client-protocol 5.10.0,
  rmcp 3.17.0, tokio 1.55.0, three 0.188.0, 3d-force-graph 1.81.7, vite
  8.4.5 and tar 8.1.12. So had Codex 0.180.0, which a prepared cell
  installs by its digest. biscuit-auth, which every grant rests on, was put
  back to 7.0.0;
- the wait doesn't cover what the dependencies bring in turn;
- OpenCode 2 wasn't run.

## Verification plan

| # | Property | Tool |
|---|---|---|
| 1 | Chain safety: no two honest machines accept different entries at one height; every entry meets its policy's quorum; tickets are single-use and expire | Quint `chain.qnt` with mailbox and relay as an adversary; quint-connect against `Chain::offer`; proptest-state-machine |
| 2 | Delivery: a kept act from a reachable author reaches every intended member at least once, enters the store at most once, in per-author order; gaps are detected | Quint `delivery.qnt`; turmoil seeds (mailbox dies mid-transfer, partitions, reconnect storms, skew) |
| 3 | Authority: a narrowed token never allows what its parent refuses; a revoked id is refused once held and for every entry not yet stored when it arrived; no message content changes a decision | Exhaustive unit matrix over action × principal × role; proptest against a reference model; the store-order rule in Quint `delivery.qnt`; trybuild compile-fail for `Information<T>` |
| 4 | Join: the admitted machine gets exactly the role the ticket named; a code is useless without its proof; expiry arithmetic cannot overflow | Quint; Kani on ticket arithmetic (not written) and the HLC's (three proofs, run in CI); a one-off Verifpal model of the handshake |
| 5 | Claims converge: overlapping claims are visible to both holders once in contact, and every machine computes the same winner | Random schedules over three engines with their own stores and feeds (`tests/runtime_network/coordination.rs` in `xenonet-service`), in place of a Quint model, which waits for a change to the protocol |
| 6 | One answer: the run's machine is the arbiter; the first answer in its store order under authority chaining to a person is the one, later ones get a refused receipt; `Hold` becomes `Refuse` after ten minutes | The same schedules check that an intent is given to one machine and that a cancel holds wherever it hadn't ended; an ask's one answer has fixed tests. Quint plus quint-connect if the protocol changes |
| 7 | Codecs: envelope, feed and chain decoding never panic; encoding round-trips; a sealed body opens only for its recipient under its head | The fuzz targets retargeted (`fuzz/`); Kani on decode bounds; proptest round trips |
| 8 | Presence converges after quiet; a restored or reinstalled machine writes from a new incarnation and never collides with its old entries; a fork within one incarnation is detected and freezes the author | turmoil plus proptest |
| 9 | Relation schema: no userset cycle or unintended inheritance across org, network, project and space roles | Alloy 6, run when the role or subject enums change |

The models live in `formal/` ([formal/README.md](../../formal/README.md)),
run by one `formal` CI job under five minutes (`npm run formal`). There is
no nightly `quint verify` (Apalache) yet; the README says why. A protocol
change edits the spec first. Not verified formally: parsers and drift
(fuzz and golden files), the UI and hook plumbing (e2e), crypto primitives
(audited crates), migrations (round-trip tests).

## Open questions for Will

Questions 1, 2, 4, 5, 8 and 11 are decided by Will; 3, 6, 9 and 10 were
decided as recommended in phase 5, and 12 to 14 and the close of 6 in
phase 6. The decided ones are on his review list, with the other calls
phase 5 took as recommended, which stand under 1, 2 and 4. Questions 15 to
17 are open. Question 7 can wait for the phase that needs it.

1. **The person's root key, the presence check and the chain rules.**
   Decided by Will on 2026-11-08. The root key lives in the first
   device's OS keychain by default and is copied to other devices by
   pairing; a hardware key (FIDO2 or a passkey) can hold it instead when
   the person enables one. Since a lost first device is then the
   identity until a second device is paired, setup offers pairing a second
   device, or exporting a recovery phrase, as the next step. A human is
   proven by the OS user-presence prompt (Touch ID, Windows Hello,
   polkit), with a hardware-key tap added for the widest acts only when a
   hardware key is enabled. The chain policy table in the domain model
   stands. A computer-use agent on the same OS account is inside the
   threat model: on macOS presence is Touch ID only, with no passphrase
   fallback, so an agent that can type cannot pass it. On Windows,
   Windows Hello with its PIN fallback is accepted (Will, 2026-11-10), and
   Linux uses polkit or a passphrase; both are marked weaker.
   Decided as recommended in phase 5 (2026-11-11), within the network
   chain's rules: a member's `rekey` takes its own signature with presence
   (`admit`); adding a relay or a mailbox widens (`widen`), and a mailbox
   follows the table's one admin with presence, not two; a mailbox may
   take itself off the list.
2. **The machine signing key.** Decided by Will on 2026-11-08: hardened
   by default. On macOS the key lives in the Secure Enclave and on Windows
   in the TPM, non-exportable: an agent that reads every file the account
   owns still cannot copy the key off the machine, though a program of
   the account can ask the element to sign. On Linux, and wherever the hardware is missing, the key is a
   file and attestation says so. Running the service as its own OS user
   stays an option behind `xenonet setup --harden` for machines without a
   secure element. The transport key stays a file on every platform.
   Decided as recommended in phase 5 (2026-11-11): the transport key is
   the iroh endpoint key, one per machine across its networks. That costs
   two things the docs name: mDNS announces one stable endpoint id on
   every LAN the machine joins, and every network the machine is in sees
   the same id. So mDNS for link/2 is the person's choice, off until they
   answer it, rather than on by default. A per-start endpoint key,
   certified by the signing key, is the later alternative.
3. **Out of contact.** May a machine that has not heard from any other
   member in ten minutes still start runs, admit, widen or answer remote
   prompts? Decided as recommended in phase 5: it holds them and answers
   only for itself. A machine is in contact with a network while it holds
   a link/2 connection to a member of it, or exchanged chain heads with
   one within ten minutes, decided per network.
4. **Answers and delegation.** Decided by Will on 2026-11-10. Allowing
   a permission prompt widens access, so an Allow needs presence, local
   and remote; a Deny can't widen anything and needs none. Delegation is
   a standing grant the person signs, not one machine acting for the
   person: it names a set of the person's own devices (from their person
   chain, or all of them) that may run provider sessions for work the
   person started on any one of them, with limits on the grant (which
   machines, which kinds of work, until when). Under it a machine may
   answer prompts with no person present, only for runs whose asker's
   attestation is `HarnessSigned` or `ProcessChecked`. Phase 3 builds the
   grant's authorization shape with tokens naming machines and networks;
   an intent made on one device fanning out to sessions on the others
   needs the stored ids of phase 4 and is built there. Decided as
   recommended in phase 5 (2026-11-11): an intent for any machine names
   an arbiter, the maker's machine by default, and only the arbiter gives
   it out, to the first valid take in its store order; there's no
   reassignment, so a stuck one ends with the person's cancel.
5. **The first cut.** Decided by Will on 2026-11-08: one person with
   many machines and several networks. Phases 2 to 4 build the person,
   machine, network, project and space chains and no org chain; orgs are
   an entry kind the `Policy` trait admits later, not a redesign, and the
   org row of the chain table stays as the default for that day. Two
   persons sharing a project is not in the first cut, so `Merge` ships
   with the data model but is exercised only by tests until then.
6. **Wire format.** Keep the line head and JSON, or move to CBOR with
   COSE_Sign1 for outside interop? Decided as recommended in phase 5: the
   `xenonet-net/2` envelope keeps the line head and JSON. Closed as
   recommended in phase 6: JSON stays, and CBOR with COSE comes only if an
   outside party needs it.
7. **Claims.** Stay advisory with a deterministic winner, or allow a
   project to name one arbiter machine for exclusive leases?
8. **Actor grants and the SSH hosts prototype.** The grants are decided
   by Will on 2026-11-10: every actor (a local actor, a bot such as Grok
   Bot or Hermes, a cloud assistant) holds one actor grant, a Biscuit
   rooted at the machine that names what the actor may read and what it
   may do (send messages, answer, start sessions, claim, hand off), each
   right scoped to the machines and networks the token names and the
   projects a receiver-side row names until phase 4's stored ids. There
   is no read-only assistant grant beside it: the cloud assistants' reads
   (`xenonet mcp assistant`), with their per-project scope, expiry,
   revoke, disable and audit, are this grant's read right. The receiver
   decides every read and act with `xenonet-authz`. Issuing or widening
   a grant needs the person's presence, as an Allow does; narrowing and
   revoking need none. The SSH hosts prototype is retired, as recommended
   here: machines join through the network, and another machine's
   sessions reach a console through its presence, its transcripts
   through the window's reads.
9. **The remote map.** Is it acceptable that other machines show as
   session cards from presence, not a relayed full graph? Decided as
   recommended in phase 5: they show as cards from presence, the window
   reads another machine's transcripts and stats over svc/2, and the
   relayed graph is deleted.
10. **Defaults.** Mailboxes named by the person, or any member may
    volunteer? Networks start titles-only? Direct LAN paths on by default?
    Decided as recommended in phase 5: mailboxes are named by the person
    in the chain, none by default and none volunteering; detail is on
    inside a network; direct paths are on, and mDNS is asked (question
    2). And what a network sees: a network's presence carries only the
    sessions in projects the person shares into it; the first network a
    machine is in shares all, and each one after starts with none.
11. **Xenolith and XenoNet's code.** Decided by Will on 2026-11-11:
    "Libraries OK, never app." Xenolith may take the libraries (`xenonet-id`,
    `-log`, `-authz`, `-net`, with `-model`, `-os`, `-text` and `-keys`), never the service, surfaces
    or adapters, and keeps running fully on its own.
12. **Xenolith's shape.** Decided as recommended in phase 6: Xenolith
    keeps its own workspace and lockfile, with path dependencies into this
    one; its key is bound to its machine by a `key(id)` fact in its actor
    grant, not a new certificate; its standalone owner is a file key now,
    marked weaker, with `xenonet-keys` later; a machine curates the spaces
    it founds; and the transport is chosen per peer, the own endpoint for
    shares to a key and XenoNet's forward for network members.
13. **Context feeds' retention and remote `user` notes.** Decided as
    recommended in phase 6: a space's chain is kept forever; its page feed
    is kept with texts apart, so a forget drops them everywhere, and the
    history stays on the curator. A note from another machine keeps
    `user` only when its Xenolith is bound to a machine whose device is an
    active device of the space's person owner.
14. **Which apps start over ACP, and the versions.** Decided as
    recommended in phase 6: Grok Build and Hermes start over ACP, and
    Claude Code's ACP adapter, an npm package, isn't taken unless Will
    wants it; Codex stays headless. The release after phase 6 is XenoNet
    0.7.2 and Xenolith 2.0.1.
15. **Terminals an agent drives.** Open. The control channel's terminal
    tool types into XenoNet's own terminals, and a shell there counts as
    the person's, so an agent can run a command that is the person's to run
    (`xenonet live allow`). Recommended: a terminal the channel opened or
    wrote to loses that for its life, and ordinary commands in it keep
    working.
16. **A split network chain.** Open. Two admins who write while out of
    contact split the chain for good, and each half refuses the other's
    entries, a removal included. Either the person settles it at a window
    with presence, with an entry that names the losing branch
    (recommended), or every machine applies a fixed rule in which removals
    win. A lowest-id rule isn't safe, since a removed machine could write a
    backdated entry.
17. **Hermes and XenoNet's tools.** Open. A Hermes session XenoNet starts
    can be sent messages but has none of XenoNet's tools. Naming the MCP
    server in `session/new` needs a way to say which session calls: a
    secret in the server's environment, taken only from a descendant of the
    agent XenoNet started. That adds a way to identify a caller, so it's
    Will's to accept.

## Risks

- Phase 2 is wide. Without the golden files from phase 1 it stalls half
  typed.
- iroh's gossip and docs crates are not stable; only core iroh 1.x is
  used, with direct fan-out until gossip 1.0.
- quint-connect is young (0.1.x); the Quint specs stand on their own if
  the bridge breaks.
- User-presence proofs differ by OS; Windows and Linux use a file key
  behind Windows Hello, polkit or a passphrase, weaker by design, which
  the person's chain records.
- TPM signing on Windows runs only on Windows hardware with a TPM:
  GitHub's Windows runners have none, so CI covers the file fallback and
  the refusal of a key that doesn't open, and the TPM path is checked on a
  real machine (the key opens after a restart and a reboot, and the
  doctor's row says how long a signature takes; feed entries are batched
  under one signature if it's over 20 ms).
- Biscuit checks on hot paths need caching; presence is checked once per
  connection, never per delta.
- Mixing old and new ids during phase 4; one id system at a time.
