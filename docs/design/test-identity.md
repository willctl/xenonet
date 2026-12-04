# The throwaway identity

Status: design, not built. A security reviewer reads it before any code.

## What it is for

Planned test setups ("slice 11") run many real XenoNet services, each its
own process in its own Linux container inside one VM, and an agent has to
form them into a network and test it with no person present. Forming a
network is the person's, on purpose: creating, joining and widening are
refused from under an agent (`crates/xenonet-cli/src/cores/supervisor.rs:99`
`refusal`, `crates/xenonet-engine/src/verify.rs:472` `person` and `:625`
`window`), and widening acts need a presence block from the person's device
(`crates/xenonet-authz/src/proof.rs:82` `VerifiedPresence::check`;
`crates/xenonet-id/src/presence.rs` `prove`). The in-process tests get round
this by calling the window door and giving the node a fake vault
(`crates/xenonet-service/tests/common/engine.rs:286` `options`, `:536`
`invite_to`, `:556` `join`; the `You` verifier at `:25` answers yes to
`person` and `window`).

The owner's decision: test machines join through a **throwaway identity**
that each test run makes and that founds its own network. It must never
touch a real identity, a network a real identity founded, or a real machine,
and it must give an agent on the person's real machine nothing it could not
do before.

## The design in one paragraph

A throwaway identity is an ordinary person chain whose entry 0 (`found`)
carries `"throwaway": true`. Because a person's id is the hash of that
entry (`crates/xenonet-log/src/person.rs:710` `person_id`), the mark is part
of the identity and every machine that holds the chain sees it, and nobody
can strip it. Its keys are software keys in the run's own state folder, its
presence check answers yes, and the service accepts this mode only when four
independent gates hold (build, start, state folder, platform). Every place a
machine takes in a person chain or a network refuses one whose mark differs
from its own mode, so a real machine never takes a throwaway network and a
throwaway machine never takes a real one. The mode opens a short list of
`/api/net/*` routes to the local API credential and nothing else.

## 1. How the identity is made and marked

- **Keys.** A new `Throwaway` vault in `crates/xenonet-keys/src/lib.rs`,
  beside `Fake` (`:134`). Like `Fake` it keeps the machine key and the device
  key as `SeedSigner` files in the run's state folder and answers presence
  with `FixedCheck(true)` (`xenonet-id/src/presence.rs:44`). It never
  touches the Secure Enclave, TPM, polkit or Windows Hello, and it seals
  nothing (the root seed goes in `root.json` as kind `file`, the existing
  weaker path, `identity.rs:320` `keep_root`). It exists only under
  `#[cfg(feature = "throwaway")]` (gate 1).
- **The mark.** `Op::Found` (`person.rs:269`) gains `throwaway: bool`.
  `write_body` (`:421`) writes `"throwaway": true` only when set, and
  `parse_body` (`:452`) reads it, so a real chain's JSON, hash and golden
  files do not change. The founding entry is signed by the root key, so the
  mark cannot be added or removed later (it would change the id).
  `Identity::found` (`identity.rs:297`) takes the mode and puts the mark in
  entry 0. `PersonChain::person()` exposes `throwaway()`.
- **Fail closed on old binaries.** An older XenoNet that parses a marked
  `found` entry must reject it rather than drop the field (a dropped field
  re-hashes to another id, so the chain fails its own id check). Build step:
  a test that feeds a marked entry to the pre-change parser shape and
  confirms rejection.
- **Kind of device.** Unchanged: `DeviceKind::Weaker` (`person.rs:113`). No
  new strength level and no change to `xenonet-authz`: the throwaway person
  is just a person whose chain no real machine holds.
- **Per run.** The harness makes a fresh state folder per run and a run id
  (`throwaway.json` inside it, see gate 3). Nothing is shared between runs,
  and the folder is deleted with the container.

## 2. How presence is satisfied, for it only

The throwaway device key is a file key and its `UserCheck` is
`FixedCheck(true)`, so `prove` (`presence.rs`) signs a real block over the
real act hash, and the receiver verifies it through the unchanged path
(`proof.rs:82`, `PresenceCheck::accept`). Nothing is skipped or special-cased
in `decide.rs`: the person's chain in this network lists this device, so the
block checks. The only thing made easy is the *asking*, and the vault that
does it is not compiled into a normal build and is chosen only by gate 2 in
`compose::keys::vault` (`crates/xenonet-service/src/compose/keys.rs:15`).
A real service, whatever its environment says, calls `System`
(`keys.rs:17`).

`Identity::prove` keeps its `at_window` argument (`identity.rs:250`). In the
mode, an allowlisted route is treated as a window call (gate 4 below sets
`auth.method = "window"`, read at
`crates/xenonet-service/src/compose/runtime/network.rs:1132`), so
`not_at_window` (`identity.rs:41`) still refuses everything else.

## 3. The gates

All five must hold; each is checked by the service itself, none by a
setting a remote machine could send.

**Gate 1, the build.** Cargo feature `throwaway` in `xenonet-keys`,
`xenonet-net`, `xenonet-service` and `xenonet-cli`. It is off in every
release and installer build (`docs/guide/releases.md`) and on only in the
lab and slice-11 build. A binary without it has no `Throwaway` vault, no
route allowlist and no `XENONET_THROWAWAY` reader, so an environment
variable on a real install does nothing. A release check
(`scripts/`, run with the release lint) fails when the release binary
contains the feature's marker string. Why it holds: the person's installed
binary physically cannot enter the mode; an env var or file is not enough.

**Gate 2, the start.** `Config` (`crates/xenonet-http/src/config.rs:15`)
gains `throwaway: Option<String>` from `XENONET_THROWAWAY=<run id>`. The mode
needs an explicit `XENONET_STATE_DIR` (`config.rs:148`) and refuses when
`instance` is `installed` or `dev` or the service is the supervised one
(`supervisor.rs:141` `supervised`), when `demo` is set, and when the port is
an installed instance's. `serve.rs:254` is the single place the vault is
chosen; it takes `Mode::Throwaway` or `Mode::Machine` and nothing else. The
mode is a start argument, not a runtime switch: there is no route, command
or message that turns it on or off.

**Gate 3, the state folder.** At start in the mode, the folder must be one of:
(a) empty (a new run), or (b) holds `throwaway.json` with the same run id
and, if a person chain is stored, one whose entry 0 is marked. It is refused
when it is the default folder of any instance (`app_dir`, `config.rs:148`
resolution, compared after `canonicalize`, so a symlink fails), when it holds
`root.json` or a device key that is a Secure Enclave or TPM key
(`keys/src/lib.rs:229` `held`), or when its store has an unmarked person
chain. `throwaway.json` is written on the first start of an empty folder.
The reverse holds too: a normal start of a folder that has `throwaway.json`
or a marked chain is refused with "this folder is a test run's", so a real
service can never open a throwaway store and the throwaway never gains a
real identity later. This is checked once at open and again before every
`Identity::found`, `adopt` (`identity.rs:447`) and `offer` (`:470`): own
chain mark must equal the mode, always.

**Gate 4, the platform.** The mode code is `cfg(target_os = "linux")`. The
person's Mac and Windows machines cannot enter it even with the feature
built in. The runtime also refuses when it cannot read `/proc` (the process
check needs it), and the lab/slice-11 harness runs only inside the VM. A
container check (`/.dockerenv`) is not used as a gate, because a file is
anyone's to make; it is the build and the folder that carry the weight.

**Gate 5, the mark crosses the network.** A node's mode (throwaway or not)
must equal the mark of every person chain it takes in:
- `NetworkPolicy` (`crates/xenonet-log/src/network.rs:394`) gets the mode;
  its `Devices` lookup (`:405` `with`) refuses a person whose chain mark
  differs. That one check sits under every `Roster` build and offer
  (`join.rs:608` `verify`, `node.rs:649`), so a roster that names a person
  of the other kind does not parse.
- `Identity::offer` and `Identity::adopt` (`identity.rs:470`, `:447`) refuse
  a chain whose entry 0 mark differs from the machine's mode, for own and
  held chains alike.
- `Node::join_invite` (`crates/xenonet-net/src/node_join.rs:225`) fails with a
  `mixed-kind` error before dialling when it was given a throwaway invite
  on a real machine or the reverse. Invites carry the founder's person id
  in their network chain, so this is read from the chain, not from a
  setting in the invite text.
- Admission (`crates/xenonet-net/src/admission.rs:28` `Refused`, `:228`
  `check`) gets `Refused::OtherKind`. A peer is admitted only as a member of
  a network this machine holds, and a machine of one kind never holds the
  other's network, so this is a second wall on link/2, svc/2 and the
  forward ALPNs, not the first.
- Frames: link/2 and svc/2 take members' bodies only through a network the
  machine holds (`link2.rs`, `svc2.rs`); signatures there are checked
  against person chains that gate 5 already filtered. The build confirms
  with a test that a body signed by the other kind's person is refused.

## 4. What opens in the mode, and what stays refused

New: `ThrowawayVerify`, a `Verify` implementation (the trait the tests' `You`
implements, `engine.rs:25`) used by `Checks` only in the mode. For the rows
below it answers `person` and `window` as passed, for any caller holding the
API credential from `api-<port>.cred`. For every other row it delegates to
the normal `Checks`, which today refuses from under an agent.

Opened (`crates/xenonet-http/src/routes/rules.rs:400-415`):
`POST /api/net/create`, `/join`, `/leave`, `/invite`, `/approve`,
`/remove`, `/replace`, `/svc/publish`, `/svc/unpublish`, `/devices/revoke`
(its own revoke only), `PUT /api/net/settings`, `/sharing`, `POST
/api/net/relays`, `/mailboxes`. Matching CLI: `xenonet net create | join |
invite | approve | set | remove | leave`, including the commands that
`crates/xenonet-cli/src/commands/net.rs:229-245` refuses as the window's
(Add a machine, revoke, new network key, mailbox naming): in the mode the
CLI passes them to these same routes.

Stays refused, in the mode as before: `/api/net/rekey`,
`/api/net/forwards/approve`, `/forwards/sign` (actor grants), every
`/api/assistant/*` and actor registration, delegations and `pair`
(`person.rs:32`, `:34`), terminals, `xenonet service install`
(`supervisor.rs:114` `yours`), tray and updates, and every route outside
`/api/net/*`. The allowlist is a constant `THROWAWAY_ROUTES` next to `RULES`
and `admit` checks it only when `config.throwaway.is_some()`; a test fails if
the list holds a route whose row is not `Nothing` or a net act.

Local only: in the mode the HTTP listener binds `127.0.0.1` (`config.host`),
so the opened routes are reachable from the container's own processes. The
agent drives them with `docker exec`.

## 5. The attacker: an agent on the person's real Mac

It has a shell as the person's user and wants the person's authority.

- **Turn the real service into a throwaway.** Gate 1: the installed binary has
  no mode. Gate 2: no env var or flag reaches `compose::keys::vault`'s
  `System` choice. Gate 3: the folder check refuses the real state folder
  (and a copy of it, since its chain is unmarked). Gate 4: not Linux.
- **Build its own binary with the feature and run it.** Already possible
  today: it can run any binary with any state folder, and the existing
  `demo` and `test` instances already use `Fake` keys that answer yes
  (`keys.rs:15`). It gets a network of its own processes and nothing else.
  It is still refused the person's routes on the real service, which it
  cannot change.
- **Join a real machine to its throwaway network, or join the real network
  from a throwaway.** Joining on the real side is a `YOU` route
  (`rules.rs:401`), refused from under an agent. If the person does it by
  mistake, gate 5 refuses at `join_invite`, `verify` and admission. The other
  way, a throwaway has no invite for a real network (an invite needs the real
  founder's window), and would refuse its roster at gate 5.
- **Use throwaway presence blocks against the real identity.** A block names
  a device key and an act hash and is checked against the receiver's copy of
  the person's chain (`proof.rs:82`). The real chain does not list the
  throwaway device, so it fails. The throwaway root key is unrelated to the
  real root.
- **Read the real root.** Unchanged: sealed to the Secure Enclave on a Mac
  (`identity.rs:320`), unopened without Touch ID.
- **Forge the mark.** A real `found` entry is the real root's signature over
  a body that fixes the id; flipping the mark gives another id nobody holds.

The one residual: a machine holding the feature build can be told to start
as throwaway by whoever starts it, so the *person* must not install the lab
build as their XenoNet. Mitigation: the lab build names itself
`xenonet-throwaway` in `--version`, uses a distinct bundle id/binary name,
and refuses `service install` unconditionally in the mode.

What it can do that it could not before: nothing on a real Mac. It gains the
ability to form networks on lab machines, which is the intended goal.

## 6. Tests

Written before the code, each from its refusal, in the crate named.

Authz matrix (`crates/xenonet-authz/tests/authz/matrix.rs`): no new principal
or decision. One new row group: "a presence from a device the chain does not
list is refused" run against a chain whose entry 0 is marked and a request
whose ground is the other kind's (proves that the rows need no special
case).

`xenonet-log` (`person.rs` tests, `network.rs`): a marked `found` round
trips and changes the id; an unmarked one's JSON and id are bit-identical to
the golden files (the files must not change); a roster naming a person of
the other kind does not parse; an old-shape parse of a marked entry fails.

`xenonet-net`: `Identity::found` marks in the mode and not otherwise;
`offer` and `adopt` refuse a differently marked chain, own and held;
`join_invite` returns `mixed-kind` both ways; `admission::check` returns
`OtherKind` when a handshake claims a network of the other kind (extend
`join_tests.rs`, `presence_tests.rs`); a body signed by a person of the other
kind is refused on link/2 and svc/2.

`xenonet-keys`: `Throwaway` exists only with the feature; its device key is a
file key; with the feature off the module does not compile in (a `compile_fail`
doc test or a `cargo check` step in the script below).

`xenonet-service` (`tests/`, as `net_svc.rs`, with a second harness beside
`common/engine.rs` that uses `ThrowawayVerify` instead of `You`):
1. Three throwaway services form a network from `create`, `invite`, `join`,
   `approve` using only the API credential, each a separate process, no
   fake verifier; refusal per gate:
2. Start with no feature: `XENONET_THROWAWAY=run1` is ignored, the service
   runs as normal and `create` is refused from under an agent.
3. Start in the mode with an installed or dev instance, `demo`, no
   `XENONET_STATE_DIR`, a default state folder, a symlink to one, or a
   folder with `root.json` of kind `sealed`: each refuses to start.
4. Start in the mode on a folder holding an unmarked person chain: refuses.
   Start normally on a folder with `throwaway.json`: refuses.
5. A real harness machine (`engine.rs`) and a throwaway: the real one's
   invite is refused at the throwaway's `join_invite` and the throwaway's at
   the real one's, both with `mixed-kind`; a forced admission by endpoint id
   is refused with `OtherKind`.
6. In the mode, `/api/net/rekey`, `/forwards/approve`, `/api/assistant/x` and
   any route outside the list keep their row's refusal from under an agent.
7. `THROWAWAY_ROUTES` holds only `/api/net/*` rows of kind `Nothing` or a
   net act, a unit test beside `rules.rs:749`.

Release (`scripts/`, run with `npm run lint:rust`): the release binary has
no `throwaway` feature (checks `cargo metadata` features of the release
profile and a marker string in the built binary).

Code touched: `xenonet-log/src/person.rs` (`Op::Found`, `write_body`,
`parse_body`, `found`), `xenonet-log/src/network.rs` (`NetworkPolicy`),
`xenonet-net/src/identity.rs` (`found`, `offer`, `adopt`, mode),
`xenonet-net/src/node_join.rs` (`join_invite`), `xenonet-net/src/admission.rs`,
`xenonet-net/src/join.rs` (`verify`), `xenonet-keys/src/lib.rs` (`Throwaway`),
`xenonet-http/src/config.rs`, `xenonet-http/src/routes/rules.rs`
(`THROWAWAY_ROUTES`, `admit`), `xenonet-service/src/compose/keys.rs`,
`serve.rs`, `compose/runtime/verify.rs` (`ThrowawayVerify`),
`xenonet-cli/src/commands/net.rs`, `cores/supervisor.rs` (`yours` in the
mode), `docs/guide/network.md`, `scripts/lab/README.md`.

## 7. For the owner to decide

1. **Cargo feature, or env and folder gates only.** The feature (gate 1) is
   the strongest wall and costs a second build for the lab. Without it the
   real installed binary contains the mode and relies on gates 2 to 5.
   Recommended: the feature.
2. **Mark every fake-keyed instance.** Today `demo`, `test`, `film` and
   `showcase` instances use `Fake` (`keys.rs:15`) and make unmarked chains
   that look real. Marking all of them (mode = "the vault is not the
   machine's own") closes that too and removes the need for a separate flag,
   but it changes the made-up worlds' ids and so some golden files under
   `test/fixtures/net/` (a deliberate re-record). Recommended: do it.
3. **Allowlist breadth.** `rekey`, actor forwards and delegation stay refused;
   say if slice 11 needs actors or A2A under a throwaway identity.
4. **The in-container process check is empty.** Inside a container no agent
   process is in the chain, so `person` already passes there; the safety
   does not depend on it, but the lab's cells for the *real* network (the
   Adytum cells that join the Mac's network by the person's hand) must never
   run the lab build. Keep the two builds and their folders separate.
5. **Expiry.** A throwaway state folder is deleted with its container. Say
   whether the service should also stop after N hours (a run id with an end
   time in `throwaway.json`) so a forgotten container does not stay up.
6. **Old-version behaviour.** Confirm that rejecting a marked entry on older
   binaries is acceptable (it is the safe failure), or that the mark needs a
   version bump of the chain format.
