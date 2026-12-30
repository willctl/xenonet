# The throwaway identity

Test setups run many real XenoNet services, each its own process in its own
Linux container, and an agent has to form them into a network with no person
present. Forming a network is the person's on purpose: creating, joining and
widening are refused from under an agent
(`crates/xenonet-cli/src/cores/supervisor.rs` `refusal`,
`crates/xenonet-engine/src/verify.rs` `person` and `window`), and widening
acts need a presence block from the person's device
([`xenolib/crates/xenolib-authz/src/proof.rs`](https://github.com/willctl/xenolib/blob/main/crates/xenolib-authz/src/proof.rs) `VerifiedPresence::check`). The in-process
tests get round this with a fake verifier and a fake vault
(`crates/xenonet-service/tests/common/engine.rs`).

Test machines join through a **throwaway identity** that each test run makes
and that founds its own network. It is built so it can't touch a real
identity or network, and so an agent on the person's real machine gains
nothing from it that it didn't have.

## Where the guarantee comes from

**The mark is an accident guard, not a wall.** An agent running as the person
can already make an unmarked, software-keyed chain (any build, any state
folder, the `Fake` vault), so refusing marked chains protects the person from
joining a test network by mistake, not from a malicious agent. What protects
the person is:

1. **The mode lives in a separate binary** (`xenonet-throwaway`, behind the
   `throwaway` feature), which the person's installed XenoNet is not and
   cannot become.
2. **Linux only.** The person's Mac and Windows machines can't run it.
3. **The real side's own refusals.** A real machine joins a network only
   from the person's window (`YOU` routes), and a real network admits only
   machines its founder's presence added. A test machine has no invite,
   presence or key for any of that.
4. **Presence is checked against the receiver's copy of the person's chain.**
   A throwaway device is in no real chain, so its blocks verify for nothing.

Not changed here, and not claimed: the same user can rewrite the real
instance's own person chain on disk (`Identity::open` doesn't tie it to
`root.json`). That is reported separately.

## 1. The identity and its mark

- A person chain's entry 0 (`Op::Found`, [`xenolib/crates/xenolib-log/src/person.rs`](https://github.com/willctl/xenolib/blob/main/crates/xenolib-log/src/person.rs))
  carries `"throwaway": true`, written only when set. A real chain's JSON,
  hash and id are unchanged. `parse_body` refuses a `throwaway` key with any
  value but `true`. The id is the hash of entry 0, so the mark can't be added
  or removed later.
- **The mark follows the vault.** `Vault::marks_chains()` (default false) is
  true for the `Fake` vault, which the demo, test, film and showcase
  instances already use (`compose/keys.rs`), and so for the throwaway
  binary. `Identity::found` marks entry 0 when the vault says so. This is
  chosen once, in `compose::keys::vault`; there is no separate throwaway
  vault. The test harness's "real" side uses a test-only `FakeUnmarked`.
- **Keys and presence.** The `Fake` vault's file keys and `FixedCheck(true)`.
  The block is a real signature over the real act hash and verifies through
  the unchanged `proof.rs` path. `decide.rs` and `xenolib-authz` don't change,
  and the device kind stays `Weaker`.
- **Old binaries** reject a marked chain, which is the right failure: a
  chain's signatures are over the re-serialized parsed body
  ([`xenolib/crates/xenolib-log/src/chain.rs`](https://github.com/willctl/xenolib/blob/main/crates/xenolib-log/src/chain.rs)), so a parser that drops the field fails
  entry 0's root signature. No version bump is needed.

## 2. One place enforces the mark: `Identity`

Person chains enter a machine only through `Identity` (`open`, `found`,
`adopt`, `offer`; `offer` is reached from join answers, chain records and
`xenonet:person` messages), and every roster and authz device lookup goes
through it. So the rule is kept there and nowhere else:

> The own chain's mark equals the vault's `marks_chains()`; held chains' marks
> equal it too.

- `open`: a held chain whose mark differs is dropped, like an unreadable one.
  An own chain whose mark differs is an error.
- `found`: marks as the vault says.
- `adopt` and `offer`: refuse a chain whose mark differs **before anything is
  written** (a test checks the order). A real machine never keeps a
  throwaway chain, so it can't hold a throwaway network's roster or verify
  its members. Admission knows only endpoint ids and needs no change: a peer
  of the other kind is in none of this machine's networks (`NotAMember`) and
  has no device to check.
- Early refusal, for honest code: the join request says which kind the joiner
  is (`node_join.rs` `join_invite`), and the inviter's `sign_in`
  (`Identity::same_kind_as`) refuses a joiner of the other kind with
  `mixed-kind` before it pairs a device or signs anything. The invite text
  carries no kind. The check in `adopt` and `offer` is the authoritative one.

## 3. The gates for the mode itself

**Build and binary.** `xenonet-cli` has `[[bin]] name = "xenonet-throwaway"`
with `required-features = ["throwaway"]`. It checks its own file name at
start. The feature is `throwaway` of `xenonet-http` (the route opening),
forwarded by `xenonet-service` and `xenonet-cli`, so a build without it has
neither the opening nor the gate. No release build enables it.
- `scripts/throwaway-rule.mjs`, run by `rust-layers.mjs`, is a whitelist over
  what `cargo metadata --no-deps` parsed, so no spelling of a manifest hides
  anything: only those three packages define the feature, with exactly the
  allowed values; no other feature (a `default` too) reaches it; no
  dependency of any kind lists it; only `xenonet-throwaway` requires it; the
  keys' `testing` feature is enabled by dev-dependencies alone; no committed
  `.cargo` config names it. `test/throwaway-layers.test.js` tests it on
  metadata fixtures.
- `npm run lint:rust`, which CI runs once, on Linux, tests and clippies the
  feature and builds the program with `--bin xenonet-throwaway`, so a feature
  build can't rewrite `target/*/xenonet`. `scripts/throwaway-binaries.mjs` then fails when
  `xenonet` holds the mode's marker or the program lacks it. `rust:bin` removes
  a `xenonet` that holds it, the release step refuses one, and Desktop's and
  the MCP launcher's pickers skip a build that holds it.

**Start.** Only this program enters the mode; no environment variable the real
binary reads does. `Config.throwaway` is set in code. It needs
`XENONET_INSTANCE=throwaway` (a dedicated instance, not a deny list: the
installed instance is `None` or `""`), an explicit `XENONET_STATE_DIR` and
`XENONET_THROWAWAY=<run id>`. It refuses off Linux and with `demo` set.

**State folder (`throwaway.json`).** Platform-neutral logic, unit-tested on
any machine (`crates/xenonet-service/src/throwaway.rs`). A default folder
(or one inside or above it, with links followed as far as the path exists) is
refused before anything is made. The first start of an empty folder makes the
run's machine, device and host keys and writes `throwaway.json`: the run id,
those three key ids, and `until` (12 hours on by default, clamped to 1 to 72).
Every later start refuses when:
- the folder is not an absolute path or has a `..` in it (checked before anything is
  resolved), the file is missing from a non-empty folder, or the run id differs;
- any of the three key files is missing, unreadable, or has an id other than
  the recorded one, or the record lacks one (a real Linux identity is file
  keys too, so key ids tell them apart);
- `root.json` is not a software key, or its id differs from the first root
  seen, which is recorded in `throwaway.json` the first start after the
  person is founded (a root in place before that first sight is recorded as
  it is: the folder was a run's, with its own keys, when it began);
- `until` has passed. While running, the service exits when `until` comes.

What the start does not check: the store's own chain. A folder whose own
person chain is of the other kind than the vault's is caught by
`Identity::open`, which refuses it with `mixed-kind`: the network doesn't open
(`net.open` is logged) and the rest of the service runs. A demo, test, film or
showcase instance whose state predates the mark has an unmarked own chain and
hits the same: delete its state folder.

The reverse: `xenonet serve` refuses a folder that holds `throwaway.json`. It
reads that file alone, never a chain in the store.

## 4. Routes the mode opens

The opening is inside `admit`
(`crates/xenonet-http/src/routes/rules.rs`), not a `Verify` implementation:
`Verify::person` and `window` get only the peer, not the route, and every
`YOU`/`WINDOW`/`Checked` row, the doctor's by-hand check and the component
socket call them, so an impl would open terminals, sign-in, cells, actors
and forwards. `Checks` stays unchanged.

With the feature, when `config.throwaway` is set, the row is in `THROWAWAY_ROUTES`, and the
call carries the file credential alone (`creds.file && !creds.token &&
!creds.wrong`), `admit` sets `by.window = true` and returns
`Caller::Machine`. Without the feature the branch and the list aren't compiled. Only `req.by.window` is set: the message path's
`auth.method` and `person_authority` (`compose/runtime/network.rs`) are not
touched, so a message never gains the person's authority.

`THROWAWAY_ROUTES`: `POST /api/net/create`, `/join`, `/leave`, `/invite`,
`/approve`, `/remove`, `/relays`, `/mailboxes`, and `PUT /api/net/settings`
and `/sharing`. Two parts are refused in the mode, in the handler
(`throwaway_refuses`, `routes/net.rs`): `start=delegate` on settings, which
issues a person delegation, and n0's relays, named as `n0` or by an
address on `*.n0.iroh.link` (compared by host, so case, scheme, port, path
and a trailing dot don't matter), on `/relays` (for the network's chain and
for the machine's own) and as `relay` on `/create`. They are n0's public
infrastructure, so a run names a relay of its own. The rest of the three
reaches nothing past the run: a relay or mailbox added, or more sharing,
widens what the network reaches and asks for presence, which the run's
test person gives as it does for `/create` and `/invite`; the entries go
in the run's own chain and state directory, and the mailbox is a member of
that network. Replace, svc publish and device revoke are added when the
tests that need them are written. Actors, A2A, forwards, rekey, delegation,
pairing, terminals, sign-in, cells, the doctor by hand, `service install`
and every route outside `/api/net/*` stay as they are. The component
socket's `on_person` asks `verify.person` and nothing on that path reads `config.throwaway`; no test pins that, it is the absence of a branch.

The listener binds `127.0.0.1` (`Config.host`), so the opened routes are
reachable only from inside the container; the agent uses `docker exec`.

## 5. What an agent on the person's Mac can do with it

- Switch the installed service into the mode: it is another binary, not a
  setting; an environment variable does nothing to the real one.
- Build the feature and run `xenonet-throwaway`: refused off Linux. If it
  patches that out, it runs its own binary with its own folder, which it can
  already do, and gets a network of its own processes.
- Join a real machine to a test network or the reverse: both are person-only
  on the real side, and `Identity` refuses the other kind (accident guard).
  A forged invite for a real network has no founder presence behind it.
- Use throwaway blocks on the real identity: its chain doesn't list the device.
- Open terminals, sign-in, actors or forwards through the mode: only the
  `THROWAWAY_ROUTES` rows change, and only in that binary.

## 6. Tests

`xenolib-log`: a marked `found` round-trips and changes the id; an unmarked
chain's JSON, hash and golden files are identical; `throwaway: false` or a
string is refused.

`xenolib-net` (`identity.rs`): `found` marks as the vault says; `offer`,
`adopt` and `open` refuse or drop the other mark, own and held, writing
nothing before they refuse; a join request of the other kind is refused (`same_kind_as`), and in `xenonet-service/tests/net_engine.rs` a machine of each kind side by side refuse to join each other.

`xenonet-http` (`rules.rs`): in the mode the file credential reaches each
`THROWAWAY_ROUTES` row as the window; the same call with a token or a wrong
credential is refused; `/api/runs/sign-in`, `/api/cells`,
`POST /api/doctor` (by hand), `/api/net/rekey`, forwards approve and
`/api/assistant/*` stay refused; without `config.throwaway` no row changes;
the list holds only `/api/net/*` rows. `routes/net.rs` tests the handler's
refusals: `start=delegate`, and n0's relays on `/relays` and `/create` (as
`n0` and by host), each answered 403 `throwaway` through `answer` with a
network that fails the test if it is reached, while a lab relay's URL passes.

`xenonet-service` (`throwaway.rs`): each start refusal in section 3, and the
first start writes the file.

`scripts/`: the layering rule fails on a crate enabling `throwaway`.

Only Linux can check that `xenonet-throwaway` builds and starts there and
that real services form a network under it. The lab's peers do
(`scripts/lab/README.md`, "The peers"): `npm run lab -- peers form` builds the
program for Linux in a Rust container, runs three of them in containers, and has
p1 create a network and invite p2 and p3 with the CLI (`net create`, `invite`,
`join`) over the file credential. Nothing in the program needed a change for
Linux. What the run showed about the setup:

- The `xenonet` command is a second program of the same build: the throwaway
  program only serves, so the lab runs the real command inside each container.
  Nothing of the real `xenonet`'s refusals is touched. It reaches its peer's
  service through `XENONET_RUNTIME_DIR`, where the service writes its credential.
- A joiner answers mDNS with `net set --mdns on` (`PUT /api/net/settings`, a
  `THROWAWAY_ROUTES` row) before it joins: the answer is kept before its endpoint
  starts, and a join's `--mdns` only dials the invite.
- A joiner's first join right after the founder made the network can be refused
  ("peer doesn't support any known protocol"); a new invite a few seconds later
  works.
- The relay, mailbox and second-network checks run on the same peers: the lab
  lists its relays in the chain with `net relay add`, names a mailbox with
  `POST /api/net/mailboxes` (the command refuses to ask), makes N1 of two
  peers with `net create`, `invite` and `join`, and sets `net share`, each
  from inside a container over the file credential, and takes them out again.
  Only `start=delegate` and n0's relays are refused (section 4).
