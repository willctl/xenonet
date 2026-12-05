# The XenoNet lab

Linux machines on the development Mac, so one XenoNet can be tested against
several machines. Each machine is an [Adytum](https://github.com/willctl/adytum)
Lima cell that runs Claude Code, the Codex CLI and a headless XenoNet,
which joins a network with the Mac's
([network.md](../../docs/guide/network.md)). The cells reach each other on a
LAN of their own, so the checks can test XenoNet's transport between
machines: direct paths, your own relays, mailboxes and catch-up, which phase
5 of the rewrite builds ([direction.md](../../docs/design/direction.md)).
mDNS can't cross the cells' LAN (below). The lab has two Linux cells, and
a third that holds many peers in containers (below).

```sh
npm run lab -- build --ref main   # the golden copy, once
npm run lab -- clone vm1          # the working cells
npm run lab -- clone vm2
npm run lab -- check              # each cell's checks, then the transport's
npm run lab -- status
```

It needs Lima 2.1.2 and Rust: the first command builds Adytum's `adytum`
command at the commit XenoNet's `Cargo.toml` pins, into `~/.xenonet-lab`
(`XENONET_LAB_ADYTUM=<path>` uses another build). It needs about 10 GB of
disk and about 1.5 GB of downloads, the tools once for the golden copy.
Nothing costs money; sessions in the cells count against your Claude and
ChatGPT plans, as on the Mac.

## The cells

| Adytum cell | What | Host id | Time zone |
|---|---|---|---|
| `adytum-lab-base-ubuntu` | Golden copy: Ubuntu 24.04, 2 CPUs, 4096 MiB, a 20 GiB disk | | UTC |
| `adytum-lab-vm1` | Clone of the golden copy | `vm1` | UTC |
| `adytum-lab-vm2` | Clone of the golden copy | `vm2` | Pacific/Auckland |

- **All of them** are open Lima cells behind the wall `wall_lab`, on the
  named network `net-lab`. They are in Adytum's own ledger and Lima folder
  (`~/.adytum`), so `adytum ls` lists them beside your other cells, and
  never in Lima's default folder.
- **The golden copy** is built and stopped. Nobody signs in to it, so no
  clone ever carries a sign-in. It's stopped with an empty machine id, so
  each clone makes its own at its first boot, and Claude Code makes its own
  machine ids there the first time it runs.
- **Working cells** are copy-on-write clones of it (`adytum clone`), which
  take close to no disk at first.
- **Host ids** are the ids the owner gives the cells when joining them to a
  network. The transport checks look for `vm1` and `vm2`.
- **Fedora isn't in the lab yet.** Adytum pins one image, Ubuntu 24.04. A
  Fedora 44 cell's first boot fails under Adytum today, so vm2 runs Ubuntu
  too, in another time zone.
- `scripts/lab/config.mjs` has the table.

## Commands

| `npm run lab -- …` | What it does |
|---|---|
| `status` | The lab's cells, the XenoNets in the running ones, and each cell's address on the lab's LAN |
| `build [ubuntu] [--ref R]` | Builds the golden copy: creates the cell, sets it up as root, installs the tools and XenoNet at git ref R (HEAD by default), checks the demo XenoNet answers, then stops it. A build that stopped halfway picks up where it was |
| `clone vm1\|vm2` | Clones a working cell, starts it, sets its time zone, puts made-up repos in `~/Projects`, and starts its two XenoNets |
| `up [vm…]` / `down [vm…]` | Starts or stops working cells |
| `push [vm…] [--ref R]` | Sends XenoNet at git ref R into running cells, rebuilds it, and restarts its services |
| `check [vm…] [--only C,…]` | Each cell's checks, then the transport checks across vm1 and vm2, then Xenolith's (below). `--only` runs just the transport or Xenolith checks named |
| `teardown [--yes]` | Removes the lab's cells, by name (not the peers') |
| `peers up [N]` | The peers (below): creates their cell and N containers (3 by default, 2 to 8), builds XenoNet in the cell, and starts a run again that was going |
| `peers form` | Starts a new run and forms the peers into one network, then shows each peer sees the others and sends a message |
| `peers check [--only C,…]` | The transport checks that need only a network, across p1 and p2 |
| `peers status` / `down` / `rm` | The peers' state and memory; stops the cell (and so the peers); removes the peers' cells by name |

## What's in each cell

- **The lab user** is Adytum's exec user, `cell`, home `/home/cell`, with no
  password and no sudo. Lima's admin user, `adytum`, is the way in and isn't
  used by the lab. git's identity is the demo world's made-up one (Nova).
- **git**, from the distribution, and **Node 22.23.3** from the official
  tarball, in `~/.local/node`, checked against `versions.json` and the
  release's `SHASUMS256.txt`.
- **Claude Code**, from its native installer, pinned to the Mac's version,
  with `DISABLE_AUTOUPDATER=1` (in `~/.claude/settings.json` and every login
  shell). **The Codex CLI**, pinned the same way, from npm into `~/.local`.
  `versions.json` holds the versions; `build` installs them.
- **XenoNet**, sent from this repo as a git bundle on `adytum exec`'s stdin
  into `~/xenonet` (the cells have no GitHub access; a push sends only the
  commits a cell lacks), built there (`target/debug/xenonet`, with rustup
  and the toolchain `rust-toolchain.toml` pins; the first build takes
  several minutes, later ones only the crates that changed), and the
  `xenonet` command in `~/.local/bin`.
- **Two XenoNets**, as systemd user services that run without anyone logged
  in (linger): `xenonet.service` on 127.0.0.1:47840, which reads the cell's
  own sessions and is the one that joins a network, and
  `xenonet-demo.service` on 127.0.0.1:47841, with made-up data. They serve
  the API only; the page isn't built. `~/.config/xenonet-lab/xenonet.env`
  holds a cell's settings: `vm2` has `XENONET_CLAUDE_USAGE=off`, so only
  `vm1` asks Anthropic for plan usage.
- **iroh-relay** in `vm1`, once a relay check has run: built in the cell at
  the version `versions.json` pins (the iroh XenoNet uses), with
  `--features server --locked`, into `~/.local/bin`. The first build takes
  a few minutes. The checks run three from config files, with TLS, never
  `--dev`, on certificates for vm1's `eth0` address from **the lab's CA**,
  which the first run makes in `~/.local/share/xenonet-lab/relay/`:

  | Relay | URL | The network |
  |---|---|---|
  | `a` | `https://<vm1's eth0 address>:3443` (QUIC address discovery on UDP 7842) | lists it |
  | `b` | `https://<vm1's eth0 address>:4443` | lists it |
  | `elsewhere` | `https://<vm1's eth0 address>:5443` | doesn't list it; vm2 adds it as its own in `relay-unlisted` |

  Each runs as a transient user service, `xenonet-lab-relay-<name>`, with
  its metrics on 127.0.0.1 (ports 9090 to 9092). The checks put the CA in
  each cell's `~/.local/state/xenonet/network/relay-ca.pem`, the setting
  XenoNet trusts a relay's own CA by ([own-relay.md](../../docs/guide/own-relay.md)),
  and start that cell's XenoNet again when it changed.
- **openssl and tcpdump**, for the lab's CA and `relay-sealed`'s capture.
- **Made-up repos** in `~/Projects` (`fixtures.mjs`), from the demo world's
  names and remotes: `atlas-api` on both cells with the same remote and the
  same commits; `atlas-web` and `labs/geofence` on `vm1`; `ledger` and
  `docs` on `vm2`; and on both, `Café Zones` (a space and an accent), a
  worktree beside its repo (`atlas-api-refunds`) and a pnpm workspace
  (`atlas-kit`). The remotes are never fetched from or pushed to.

## On the Mac

- **Adytum's command** in `~/.xenonet-lab/bin/adytum`, with the commit it
  was built from in `~/.xenonet-lab/adytum.rev`. The lab builds it again
  when XenoNet's pin moves.
- **The cells** in Adytum's ledger and Lima folder, `~/.adytum`.
- Nothing is added to `~/.ssh/config`, and the lab keeps no password.

## Networking and root

- **Adytum's rules** hold in every cell
  ([Adytum's design](https://github.com/willctl/adytum/blob/main/docs/design.md)):
  no mounts, no port forwards, Lima's own forward-all turned off, no proxy
  settings copied in, and a firewall loaded at every boot.
- **One LAN.** `net-lab` is a Lima `user-v2` switch, made with the first
  cell on it and removed with the last. Each cell's one interface, `eth0`,
  is on it: the cells reach each other there over TCP and UDP, and reach the
  internet. The Mac can't reach a cell on it, and nothing a cell listens on
  is forwarded, so XenoNet's paths in the lab are between cells. `status`
  shows each cell's address.
- **No multicast between the cells.** `user-v2` carries unicast between
  guests and nothing else, so mDNS can't find another cell,
  `lan-multicast` and `mdns` say `owner` with that reason, and XenoNet's
  direct paths come from addresses it is given. Container cells in one
  Lima cell share a bridge that carries mDNS (Adytum's README, `--network`).
- **The relays are on `eth0`.** The relay checks put the lab's relays on
  vm1's `eth0` address, since vm2 reaches vm1 nowhere else.
- **The Mac's loopback is blocked** by Adytum's firewall: a cell can't
  start a connection to the user-v2 gateway (`host.lima.internal`, which
  maps to the Mac's 127.0.0.1, where XenoNet's API listens), to Lima's
  user-mode host address, or to any private range but its own network's.
  DNS still works. XenoNet's API listens on 127.0.0.1 in the cells and on
  the Mac, so it isn't on the LAN.
- **Root comes only from the Mac**, through `adytum exec --root`. The lab
  user has no sudo, so an agent in a cell can't lift the firewall. The lab
  uses root for its own setup, the checks' firewall rules, the clock and
  the packet capture.
- **Commands** reach a cell through `adytum exec <cell> -- <command>`, which
  runs as the lab user, passes stdin through when it isn't a terminal, and
  exits with the command's code. It gives a command no terminal; for a
  shell of your own, use Lima's, in Adytum's Lima folder:
  `LIMA_HOME=~/.adytum/lima limactl shell adytum-lab-vm1 sudo -iu cell`.

## Each cell's checks

`npm run lab -- check` first runs these in each running cell, one `ok` or
`FAIL` line apiece:

1. both XenoNets answer, on 127.0.0.1:47840 and :47841 (two checks);
2. a server on the Mac's 127.0.0.1 can't be reached through any address the
   cell could take for the Mac (`host.lima.internal`, each default gateway
   and Lima's user-mode host address), while the internet can (two);
3. the cell has an address on the lab's LAN (`eth0`);
4. XenoNet's API listens on 127.0.0.1 only, and nothing is mounted from
   the Mac (two);
5. only made-up names: git's is Nova, and the Mac's own names appear
   nowhere in the cell's users, groups or git config;
6. the lab user's `sudo` is refused, and `adytum exec --root` works.

## The transport checks

Then it runs the transport checks (`transport.mjs`) across vm1 and vm2.
The ones that need only a network also run across the peers with no owner
(`peers check`, below). Each prints one line:

- `ok` or `FAIL`;
- `wait`: not in this build yet. The check needs phase 5 code that the
  cells' XenoNet was built without. The lab looks for the commit that lands
  each piece in the history the cell was built from, by its subject
  (`LANDS` in `transport.mjs`): `feat(net): … link/2 …` (commit 9),
  `… holder …` (10), `… mailboxes …` (11), `… several networks …` (13)
  and `… self-hosted relays …` (13b, the own relays the relay checks need).
  `push` the cells once it lands;
- `owner`: the check needs something only you can set up, and says what;
  with the stand-in an agent uses instead;
- `skip`: vm1 and vm2 aren't both running. The line still says what this
  checkout waits on.

Only `FAIL` makes `check` fail.

| Check | What it shows | Waits on | You set up | An agent uses | What it changes, and puts back |
|---|---|---|---|---|---|
| `lan-udp` | vm1 and vm2 reach each other over UDP on their LAN (`eth0`) | | | | nothing |
| `lan-multicast` | multicast from vm1 reaches vm2, as mDNS needs | | nothing: `user-v2` can't carry it (above) | | nothing |
| `mdns` | mDNS finds the other machines, and the path to each is direct | link/2 | the network, and multicast between the cells (above) | `simulate net-founder` | nothing |
| `lan-message` | a message on the LAN arrives in under 1 s | link/2 | the network | the delivery tests | two stand-in sessions |
| `relay` | with vm1↔vm2 UDP dropped by nft, they link through relay `a` or `b` in vm1, TLS from the lab's CA, and vm2's doctor rows for both say ok, "a CA you added" | link/2, own relays | the network, and relays `a` and `b` in it | the relay tests (`relay_tests.rs`) | starts the relays, puts the CA in each cell, drops the UDP; then stops the relays and lifts the UDP |
| `relay-sealed` | the text of a message through the relay is nowhere in a capture of vm1's `eth0`, while the relays' byte counters show it went through them | link/2, own relays | as `relay` | `a_relay_sees_who_talks_never_what`, which reads what the relay itself sees | as `relay`, and a tcpdump of vm1's `eth0`, deleted afterwards |
| `relay-unlisted` | vm2 adds `elsewhere` as its own relay; messages still come, and `elsewhere` never sees vm1 (its `unique_client_keys` stays at 1) | link/2, own relays | as `relay` | `a_relay_the_network_doesnt_list_is_never_used` | as `relay`, and `elsewhere` as vm2's own relay, taken out afterwards |
| `relay-down` | stopping vm2's home relay moves vm2 to the other in 60 s, messages still come, and vm2's doctor names the one that's down | link/2, own relays | as `relay` | `a_relay_going_down_moves_relay_only_machines_to_another_listed_one` | as `relay`, and stops vm2's home relay |
| `mailbox` | after `down vm2`, a mailbox delivers to vm2 once it's back, the sender offline | link/2, mailboxes | the network, and the Mac as its mailbox | `simulate host-offline` | stops vm2 and vm1's XenoNet, starts both again |
| `gap` | after a partition, vm2 fills its gap from vm1 | link/2, holders | the network | the turmoil tests | cuts vm2 off the LAN but for the user-v2 gateway (DNS; `adytum exec` comes in over vsock), lets vm1 alone back, then lifts it |
| `skew` | vm2's clock 3 min ahead is ordered by it; 6 min ahead is accepted, clamped to 5 min, and the doctor shows the skew | link/2 | the network | `simulate host-skew` | vm2's clock, with NTP off, then back on |
| `networks` | vm1 in N1 and N2, vm2 in N2 only: vm2 sees nothing of N1 | link/2, networks | the network (N2), and N1 | the several-networks tests | two stand-in sessions |
| `restore` | a restored state dir starts a new incarnation and doesn't freeze | | the network | `simulate net-frozen` | copies vm2's `~/.local/state/xenonet` aside, writes past it, restores it, drops the copy |

**`relay-down` is a known failure, and the relay checks after it can be
flaky.** It passes in some runs. After a run that stopped or restarted
relays, the next relay check can stall at its setup ("p2's path to p1 didn't
move to a relay"). The assertion each check makes still holds when it gets
that far. When a relay stops, iroh (1.4.1, and
the same code in 1.4.2, 1.5.0 and 1.6.0) can keep the dead relay's path
selected on a machine that has two connections to a peer: the selector keeps
its old path, with the RTT it had before, over a new one through the other
relay that isn't meaningfully faster. Links then stay open and carry nothing
until QUIC's idle timeout, and the check fails with "didn't move" or "no
message". XenoNet doesn't work around it: a probe of the relay can't tell a
stopped relay from a live one behind a proxy, and costs a handshake a second
per relay. It goes when iroh's selector drops a path whose relay is
disconnected.

**How they test it.** A check messages and hands off between *stand-in
sessions*: a made-up Claude Code session in a cell's `~/Projects/atlas-api`
(or `atlas-web`), which XenoNet hears of through `xenonet hook claude` and
which calls the engine's tools (`peers`, `send`, `inbox`, `handoff`,
`claim`) through `xenonet mcp`, as a real session would. A message is a
loose entry, a handoff a kept one. The partitions are nft rules in a table
of their own (`xenonet_lab_check`), which every `check` lifts first and a
reboot forgets. The clock is set as root, from the Mac's time.

**What they read** from `xenonet net status --json` in each cell, besides
what's there today (`network`, `hosts[].id`, `hosts[].online`, `frozen`):
`networks[]` once a machine may be in several, the network's `relays`
(URLs) and `mailboxes` (host ids), `hosts[].path` (`direct` or `relay`),
`hosts[].found` (how its address was found, `mdns` among them),
`hosts[].skewMs` (that machine's clock ahead of this one's, measured on the
hello) and `self.hlcAheadMs` (this machine's HLC ahead of its own clock).
The skew check also looks for vm2 in `xenonet doctor --json`, and the relay
checks read its relay rows (`network.relay.<host:port>`), `relaysHere.url`
(the machine's home relay) and the relays' metrics. The phase 5
commit that adds each one names it so, or changes `transport.mjs` with it.

### Setting up the network (you)

XenoNet refuses creating a network, joining one, and widening one (a relay,
a mailbox) from under an agent, so these are yours. The checks read the
cells' state and say which is missing.

1. **The network.** In the Mac's XenoNet window, start a network, then
   **Add a machine** with host id `vm1`, and run the line it shows inside
   the cell: `LIMA_HOME=~/.adytum/lima limactl shell adytum-lab-vm1 sudo -iu cell`,
   then paste it. The same for `vm2`.
   Say yes to finding machines on the LAN (mDNS) when it asks.
2. **The relays** (for `relay`, `relay-sealed`, `relay-unlisted` and
   `relay-down`). Run `npm run lab -- check --only relay` once: it builds
   and starts relays `a` and `b` in vm1, has both cells trust the lab's CA,
   and says their URLs, `https://<vm1's eth0 address>:3443` and `:4443`.
   Add both as relays of the network in the Mac's window (**Network
   settings › Relays › Add to** the network; it asks you, and the founder
   or a second window host approves), then run
   `npm run lab -- check --only relay,relay-sealed,relay-unlisted,relay-down`.
   The Mac doesn't need the lab's CA: only the cells reach the relays (the
   Mac can't reach `eth0`).
3. **The mailbox** (for `mailbox`). In the Mac's XenoNet window, Network
   settings › Mailboxes, choose Make a mailbox beside the Mac, and answer
   Touch ID. `xenonet net mailbox` lists the mailboxes from a terminal;
   naming one there is refused, since it asks you.
4. **A second network** (for `networks`). Make N1 of the Mac and vm1 only,
   and share `atlas-web` into N1 and no other network. The first network
   stays N2, with vm2 and `atlas-api`.

An agent doesn't do these. It looks at the same states in XenoNet Dev
with the `simulate` kinds in the table (AGENTS.md), and at the tests named
there.

macOS may ask once, in a window, whether XenoNet may reach the local
network, when its endpoint first uses the LAN. That's yours to allow.

## The peers

Many XenoNets in one cell, with no person to join them. `adytum-lab-peers` is
one more Lima cell, behind the lab's wall, made with containers on. Each peer
`p1`, `p2`, … is a runc container in it (gVisor, Adytum's default, gives a
container on a named network no loopback, and XenoNet's API listens on
127.0.0.1) (`adytum-lab-peers-p1`, …), all on
the Adytum named network `net-peers`: one bridge, which carries multicast, so
mDNS finds the others (the two VMs' `user-v2` switch can't). They are the
peers' host ids.

```sh
npm run lab -- peers up 3     # the cell, XenoNet built in it, three containers
npm run lab -- peers form     # a new run, one network of the three, shown working
npm run lab -- peers check    # mdns, lan-message, gap, restore
npm run lab -- peers down     # stops the cell and with it the peers
npm run lab -- peers rm       # removes adytum-lab-peers and its containers, by name
```

- **The build.** `peers up` sends XenoNet as the lab does (a git bundle on
  `adytum exec`'s stdin, into `~/xenonet` in the peers' cell) and compiles it in
  `rust:1-bookworm` in that cell: `xenonet`, then `xenonet-throwaway` with
  `--features throwaway --bin xenonet-throwaway`, stripped, into `~/peers-bin`.
  The peers run `node:22-bookworm` (git, curl and Node are in it), the same
  libc as the build. Both images are pinned by digest in `config.mjs`. A build
  of a commit already built is skipped, and a container whose programs are
  from that commit isn't copied to again.
- **The run.** Each peer runs `xenonet-throwaway serve` with
  `XENONET_INSTANCE=throwaway`, its own state folder (`~/peer-state`),
  `XENONET_THROWAWAY=<run id>` (`peers form` makes a new one, and each peer's
  state with it) and `XENONET_THROWAWAY_HOURS=1`: a run ends after an hour,
  and `peers form` starts the next. The service reads nothing of the cell's
  and asks Anthropic for no plan usage.
- **No person.** `peers form` runs `xenonet net create`, `invite` and `join`
  inside the containers. The throwaway program opens those routes to the
  API's file credential (`THROWAWAY_ROUTES`,
  [test-identity.md](../../docs/design/test-identity.md)), and its keys and
  presence are the throwaway identity's, so nothing is asked of a person and
  nothing is weakened in the real `xenonet`, which refuses a throwaway
  network and which no peer runs as its service. mDNS is on.
- **The checks.** `peers check` runs `mdns`, `lan-message`, `relay`,
  `relay-sealed`, `relay-unlisted`, `relay-down`, `mailbox`, `gap`, `networks`
  and `restore` across p1 and p2 (p3 is the mailbox and N1's second member)
  with the same code the VMs' checks use (a check names its pair of
  machines, `ctx.pair`). The gap's cut and the relay checks' UDP drop are made
  in the peers' cell, on the bridge, by the containers' MAC addresses, since
  a container holds no capabilities. `skew` needs root to set a clock and
  says so.
- **What the lab adds, and takes out again.** Where the owner would use the
  Mac's window, the lab uses the throwaway mode's routes
  ([test-identity.md](../../docs/design/test-identity.md), section 4), from
  inside the containers, with the API's file credential: the relays go into
  the network's chain (`xenonet net relay add`), the mailbox is named with
  `POST /api/net/mailboxes` (the command refuses to ask), and N1, a second
  network of p1 and p3, is made with `net create`, `invite` and `join`, with
  `net share` giving p1's atlas-web to N1 and its atlas-api to the peers'
  network only. Each check removes what it added.
- **The relays run in the cell,** as processes of the lab user (the cell has
  no user manager), `iroh-relay` built once in the build image at the version
  `versions.json` pins. Their TLS is the lab's CA, on a certificate for the
  cell's address on the peers' bridge (the address the peers reach it at);
  each peer gets the CA in `~/peer-state/network/relay-ca.pem` and starts its
  XenoNet again. A relay named `n0` is refused in the mode (n0's relays are
  the internet's, not the test network's).
- **`claude` is a stub.** XenoNet follows Claude Code's sessions only where
  `claude` is on the PATH, and the stand-in sessions are made up, so each
  container has a `~/bin/claude` that answers `--version` and runs nothing.
  A stand-in session on another machine is listed by an agent id and its
  machine, never by its own session id, and only while it's registered with no
  tool process running.
- **How mDNS is shown.** This build's `hosts[].found` never says `mdns` (it lists
  records, invites and kept feeds), so `mdns` shows it by what only mDNS can do:
  p2 is cut off the bridge but for p1 (multicast and ARP stay), both start
  again so each holds the other's old address, and they find each other with no
  relay and no third machine to tell them. With mDNS off on p2 it doesn't.
- **What it costs** (an M3 Max, 4 CPUs and 6 GiB for the cell): making and
  starting the cell about 1 minute; the build about 2 minutes (the Rust
  toolchain, the dependencies and both programs, once; a later build of
  another commit is incremental); the cell and three containers 30 seconds;
  `peers form` about 25 seconds. The cell holds about 9 GiB of its 19 GiB disk
  (the build's target folder among it), and a peer's XenoNet takes 70 to 80 MB.
- **Open ends.** `skew` needs root to set a clock, which a container lacks.

## Xenolith in the lab

After the transport checks, `check` runs Xenolith's (`xenolith.mjs`, with
the steps inside a cell in `xenolith.sh`). They print the same five words.
A check waits (`wait`) until the history the cell was built from has the
commit that lands what it needs, found by its subject (`XLANDS` in
`xenolith.mjs`): `feat(xenolith): … upgrade …`, `… sync/2 …`, `… join/1 …`,
`… holding …` (holders), `feat(xenolith,…): … shared mode …`, and one that
isn't built yet, the commit that lets XenoNet mint Xenolith's grant
(`key(id)` and `forward(xenolith/sync/2)`), whose subject names
"Xenolith's grant".

**How Xenolith gets into a cell.** As XenoNet does: from the checkout `push`
put in `~/xenonet`. The first Xenolith check builds `xenolith` and
`xenolith-service` in `~/xenonet/xenolith/rust` (debug, without the tray),
once per commit; the first build takes several minutes. Nothing is
installed. Each lab Xenolith has its own home and folder in
`~/.local/share/xenonet-lab/xenolith/<name>/` (`curator` in vm1, `member` in
vm2, `holder` in vm3) and runs as a transient user service,
`xenonet-lab-xenolith-<name>`, on a free port of 127.0.0.1, with sync/2 on
UDP 47851 of every address, no relay and no mDNS. Its curator never runs, so
a note waits in the inbox for the check to read.

**The code.** A join's code is typed by whoever joins. The lab stands in
for that person: it carries the code from vm1's `xenolith invite` to vm2's
`xenolith join` on standard input, never in an argument or in what it
prints. When vm1's invite is refused, the check says `owner` and what you
run instead.

| Check | What it shows | Needs | You set up | An agent uses instead | What it changes |
|---|---|---|---|---|---|
| `xenolith-join` | vm2 joins vm1's `project:atlas-api` in own mode, by `xenolith invite` on vm1 and `xenolith join` on vm2, and vm1's page reaches vm2; vm1's share names vm2's endpoint at write | vm1, vm2; sync/2, join/1 | nothing, unless the invite is refused | `crates/net/tests/join.rs`, `xenolith/test/join.mjs` | a new curator in vm1 and member in vm2, which stay for the next checks |
| `xenolith-notes` | a note left on vm2 reaches vm1's inbox by sync, stamped `key:<vm2's key>`, source `agent`; the page vm1 files comes back to vm2 | as above | as above | `xenolith/test/sync.mjs` | a note and a page in vm1, which stay |
| `xenolith-offline` | vm2's Xenolith stopped while vm1's page changes catches up when it's back; a note left on vm2 with vm1 stopped reaches vm1 when it's back | as above | as above | `xenolith/test/sync.mjs` | stops vm2's Xenolith, then vm1's, and starts both again |
| `xenolith-holder` | with vm1's Xenolith stopped, vm2 fills its gap from vm3's holder copy | vm1, vm2, vm3; holders | a third cell: the lab has none, so this skips | `crates/net/tests/holders.rs` | a member in vm3 at read; stops vm2's, then vm1's, and starts both again |
| `xenolith-shared` | with both cells in a XenoNet network and Xenolith's grant in each, a space shared into the network reaches vm2 over XenoNet's forward, vm1 a bound, connected peer | vm1, vm2; shared mode, Xenolith's grant | the network, the grants, the share (below) | `crates/xenonet-service/tests/xenolith.rs` | the lab's Xenoliths, when the checks before haven't made them |
| `xenolith-rehearsal` | the cutover's rehearsal: a 1.x curator and satellite with a queued note, 2.0's `upgrade --run`, `upgrade --undo`, and 1.x syncing again | vm1; the upgrade gate | 1.10.0's tag in this checkout | the upgrade tests in `xenolith/test/spaces.mjs` | builds 1.10.0 in `~/xenolith-1x`; two Xenoliths on vm1's 127.0.0.1, deleted afterwards |

**The rehearsal** (phase 6's revision 33, step g) runs in vm1 alone,
since 1.x serves only on 127.0.0.1. `check` pushes the tag
`xenolith-v1.10.0` to the branch `xenolith-1x` in vm1, builds it in a
worktree of its own, `~/xenolith-1x`, and then, in
`~/.local/share/xenonet-lab/xenolith-rehearsal/`, one line a stage:

1. `built`: both builds are there;
2. `1x-synced`: a 1.x curator ("desk", HTTP on 127.0.0.1:47863) with a page,
   and a 1.x satellite ("tower", 47864) paired with `pair offer` and
   `pair join`, holding the page;
3. `queued`: desk stopped, a note left on tower waits in its inbox;
4. `upgraded`: both stopped and copied (folder, config and state), 2.0
   started on each (sync on 127.0.0.1:47861 and 47862), its dry run says
   the upgrade waits and the folders are untouched, `upgrade --run` on
   desk then tower; desk's space has its marker, and tower's copy is moved aside
   with the queued note in it;
5. `rolledback`: the written rollback order, `upgrade --undo` on both with
   2.0 running, 2.0 stopped, the config and state put back from the copy;
   both folders are as 1.x left them, byte for byte;
6. `1x-again`: 1.x started again on both, and tower's queued note reaches
   desk.

The first FAIL ends it. Everything it made is deleted afterwards; the
worktree and its build stay for the next run.

### What you set up for Xenolith

- **1.10.0, for the rehearsal.** The rehearsal says `owner` when this
  checkout has no tag `xenolith-v1.10.0`: run
  `git fetch origin tag xenolith-v1.10.0`, then
  `npm run lab -- check --only xenolith-rehearsal`.
- **A join by hand**, only when vm1's invite is refused. In vm1
  (`LIMA_HOME=~/.adytum/lima limactl shell adytum-lab-vm1 sudo -iu cell`), with the lab curator's home and folder,
  `XENOLITH_HOME=~/.local/share/xenonet-lab/xenolith/curator/home XENOLITH_DIR=~/.local/share/xenonet-lab/xenolith/curator/wiki ~/xenonet/xenolith/rust/target/debug/xenolith invite project:atlas-api --level write`.
  In vm2, the same with `member` for `curator`:
  `… xenolith join <the invite> --at <vm1's eth0 address>:47851`, and type
  the code vm1 showed when it asks. The code works once, for ten minutes.
- **Shared mode**, once the grant's minting is built (the check waits until
  then). The cells in one network with this Mac, as host ids vm1 and vm2
  (step 1 of "Setting up the network"); Xenolith's grant for each cell's lab
  Xenolith, approved in the Mac's XenoNet window and piped into
  `xenolith sync grant` in that cell, with that Xenolith's home and folder as
  above; then `project:atlas-api` shared into the network: vm1's curator
  drafts the entry (`xenolith spaces draft`), a device of yours signs it
  with your presence in the Mac's window, and the curator sequences it
  (`xenolith spaces sequence`). The check says which of these is missing.
- **A third cell**, for `xenolith-holder`. The lab has two; the check skips
  until `config.mjs` has a `vm3` and it runs.

## Signing in (the owner, after the cells are built)

The lab never signs in to anything and never copies a sign-in between
machines. Sign in inside each cell yourself, with the same accounts as the
Mac. Run these in a terminal on the Mac; for `vm2`, write `adytum-lab-vm2`
for `adytum-lab-vm1`. The shell is Lima's own, as Lima's admin user, then
`sudo -iu cell`, since `adytum exec` gives a command no terminal:

```sh
LIMA_HOME=~/.adytum/lima limactl shell adytum-lab-vm1 sudo -iu cell
```

**Claude Code**

1. In that shell, as `cell`, run `claude`. Answer the first-run questions
   (the theme, and whether to trust the folder), and pick the claude.ai
   account (Pro, Max, Teams or Enterprise) when it asks how to log in.
2. No browser can open in the cell, so Claude Code prints a login URL.
   Press `c` to copy it (or select it in the terminal), and open it in the
   Mac's browser. Sign in with the Mac's account and authorize.
3. The page shows a code. Paste it into the cell's terminal at
   `Paste code here if prompted`, and press Enter. Claude Code says
   `Login successful`; press Enter again.
4. Leave with `/exit`. The sign-in is in the cell's
   `~/.claude/.credentials.json`, readable by `cell` alone.

**Codex**

1. In the same shell, run `codex login --device-auth`. It prints a URL and
   a code, and waits; no port is forwarded into a cell, so the browser
   sign-in that redirects to `localhost:1455` can't reach it.
2. Open the URL in the Mac's browser, sign in with the Mac's ChatGPT
   account, and enter the code. Codex says it's signed in.
3. `exit`, twice. The sign-in is in the cell's `~/.codex/auth.json`; the
   lab's `~/.codex/config.toml` keeps it in that file rather than a
   keyring, as on the Mac.

Then `npm run lab -- status` shows both cells as before, and the real
XenoNet in each (port 47840) starts showing that cell's sessions.

## Changing things

- **Another branch of XenoNet**: `npm run lab -- push --ref <branch>`.
- **Newer tools**: change `versions.json` and build the golden copy again.
- **A newer Adytum**: move the pin in `Cargo.toml`; the next `npm run lab`
  builds it. Cells made by an older Adytum keep their rules until they're
  cloned or made again.

## Resets and teardown

- **Hard reset of a working cell** (it loses its sign-ins): sign out inside
  it, `adytum rm adytum-lab-vm1`, then `npm run lab -- clone vm1`.
- **Checkpoint and restore**, by hand: `npm run lab -- down vm1`, then
  `adytum clone adytum-lab-vm1 adytum-lab-vm1-ckpt`. To restore,
  `adytum rm adytum-lab-vm1`, `adytum clone adytum-lab-vm1-ckpt adytum-lab-vm1`
  and `npm run lab -- up vm1`. Teardown doesn't know a checkpoint's name;
  remove it with `adytum rm`.
- **Rebuild the golden copy**: `adytum rm adytum-lab-base-ubuntu`, then
  `npm run lab -- build`. Working cells cloned from it stay as they are.
- **Teardown**: sign out inside each cell you signed in to (`/logout` in
  Claude Code, and `codex logout`), so its tokens don't outlive it. Then
  `npm run lab -- teardown --yes`. It removes the lab's cells by name, never
  by pattern, and refuses while a running cell still has a sign-in.
  Lima's cached OS images stay; don't run `limactl prune`, which empties
  Lima's whole cache.

## Disk

Clones share blocks with their golden copy, and `du` counts shared blocks
once for each clone, so check free space with `df`. A cell's disk file
doesn't shrink when the guest deletes files; cloning it again from its
golden copy does.
