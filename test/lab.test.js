// The VM lab (scripts/lab): the hash it gives each VM for sudo, the
// settings in its templates, the made-up repos it puts in each VM, and the
// transport checks, run against a made-up lab. Nothing here starts a VM.
import { bash, runBash } from "./harness/bash.js";
import { test, after } from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { spawnSync } from "node:child_process";
import { fileURLToPath } from "node:url";
import { PEERS, PEER_CELLS, PEER_RUNTIME, isPeer, peerCell, peerIds, BASES, VMS, LAB_CELLS, HOST_ID, LAN_DEV, LAB_USER, WALL, NETWORK, SIZE, adytumPin, labPaths, shellLine, envFileText, guestScript, shq } from "../scripts/lab/config.mjs";
import { BRIDGE_HEAL, BRIDGE_UDP_HEAL, bridgeUdpRules, PEER_CHECKS, PEER_OWNER, bridgeRules, CHECKS, LANDS, OWNER, RELAY_CHECKS, metric, missing, relayRow, runCheck, rules, addrsOf, networksOf, sharedNetwork } from "../scripts/lab/transport.mjs";
import { REPOS, reposFor, reposScript } from "../scripts/lab/fixtures.mjs";
import { XCHECKS, XLANDS, XOWNER, NAMES, OLD_TAG, REHEARSAL, SPACE, folderPath, rehearsalVerdict, runXCheck, xenolithOps, xmissing } from "../scripts/lab/xenolith.mjs";

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const lab = (...p) => path.join(root, "scripts", "lab", ...p);
const made = [];
const tmp = () => {
  const dir = fs.mkdtempSync(path.join(fs.realpathSync.native(os.tmpdir()), "xenonet-lab-"));
  made.push(dir);
  return dir;
};
after(() => made.forEach((dir) => fs.rmSync(dir, { recursive: true, force: true, maxRetries: 10 })));

const H = "/Users/me";

test("the cells: host ids, a golden copy each clones from, names teardown knows, Adytum's names", () => {
  for (const [id, vm] of Object.entries(VMS)) {
    assert.match(id, HOST_ID);
    assert.ok(BASES[vm.base], `${id}'s golden copy`);
    assert.ok(LAB_CELLS.includes(vm.cell));
  }
  for (const b of Object.values(BASES)) assert.ok(LAB_CELLS.includes(b.cell));
  // Adytum's names: cells adytum-…, a wall wall_…, a network net-….
  for (const name of LAB_CELLS) assert.match(name, /^adytum-[a-z0-9-]+$/);
  assert.equal(new Set(LAB_CELLS).size, LAB_CELLS.length);
  assert.match(WALL, /^wall_[a-z0-9_]+$/);
  assert.match(NETWORK, /^net-[a-z0-9-]+$/);
  // Teardown takes the working cells before the golden copy they came from.
  assert.deepEqual(LAB_CELLS.slice(-Object.keys(BASES).length), Object.values(BASES).map((b) => b.cell));
  // Room for XenoNet's Rust build.
  assert.ok(SIZE.diskGib >= 20 && SIZE.memoryMib >= 4096);
  // Only one cell asks Anthropic for plan usage, and the two disagree on the time.
  assert.equal(Object.values(VMS).filter((v) => v.env.XENONET_CLAUDE_USAGE !== "off").length, 1);
  assert.notEqual(VMS.vm1.timezone, VMS.vm2.timezone);
  for (const vm of Object.values(VMS)) assert.match(vm.timezone, /^[A-Za-z_]+(\/[A-Za-z0-9_+-]+)*$/);
  assert.equal(LAN_DEV, "eth0");
  assert.equal(LAB_USER, "cell");
  assert.equal(shellLine("adytum-lab-vm1"), "LIMA_HOME=~/.adytum/lima limactl shell adytum-lab-vm1 sudo -iu cell");
});

test("the lab's Adytum is the rev Cargo.toml pins, in ~/.xenonet-lab unless XENONET_LAB_ADYTUM names another", () => {
  const rev = adytumPin(fs.readFileSync(path.join(root, "Cargo.toml"), "utf8"));
  assert.match(rev, /^[0-9a-f]{40}$/);
  assert.throws(() => adytumPin("[workspace.dependencies]\nadytum = { path = \"../adytum\" }\n"), /pins no Adytum rev/);
  const own = labPaths({ env: {}, home: H });
  assert.equal(own.adytum, path.join(H, ".xenonet-lab", "bin", "adytum"));
  assert.equal(own.adytumRev, path.join(H, ".xenonet-lab", "adytum.rev"));
  assert.ok(own.ownAdytum);
  const other = labPaths({ env: { XENONET_LAB_ADYTUM: "/build/adytum" }, home: H });
  assert.equal(other.adytum, path.resolve("/build/adytum"));
  assert.ok(!other.ownAdytum);
});

test("a VM's settings file and guest.sh's values are quoted for the shell", { skip: !bash && "Bash is required" }, () => {
  assert.equal(envFileText(VMS.vm2.env), "XENONET_CLAUDE_USAGE=off\n");
  assert.equal(envFileText({}), "");
  assert.throws(() => envFileText({ X: "a\nB=c" }), /bad setting/);
  assert.throws(() => envFileText({ "lower": "x" }), /bad setting/);
  const script = guestScript("vm", { HOST_ID: "vm1", LINE: `it's "quoted" $HOME` }, "echo body\n");
  assert.equal(script, `export STEP='vm'\nexport HOST_ID='vm1'\nexport LINE='it'\\''s "quoted" $HOME'\necho body\n`);
  const r = runBash( ["-c", `${script.replace("echo body", 'printf "%s|%s" "$STEP" "$LINE"')}`], { encoding: "utf8" });
  assert.equal(r.stdout, `vm|it's "quoted" $HOME`);
  // The Node scripts inside guest.sh read the values from their environment.
  assert.equal(runBash(["-c", guestScript("vm", { HOST_ID: "vm1" }, "node -p process.env.HOST_ID")], { encoding: "utf8" }).stdout.trim(), "vm1");
  assert.throws(() => guestScript("rm -rf", {}, ""), /bad step/);
  assert.throws(() => guestScript("vm", { "A;B": 1 }, ""), /bad variable/);
  assert.equal(shq("a'b"), `'a'\\''b'`);
});

test("versions.json pins Node with its checksum, Claude Code, Codex, and iroh-relay at the workspace's iroh", () => {
  const v = JSON.parse(fs.readFileSync(lab("versions.json"), "utf8"));
  const iroh = fs.readFileSync(path.join(root, "Cargo.lock"), "utf8").match(/^name = "iroh"\nversion = "([^"]+)"/m)?.[1];
  assert.ok(iroh, "Cargo.lock pins iroh");
  assert.equal(v["iroh-relay"], iroh, "the relay check's iroh-relay is the iroh XenoNet uses");
  assert.match(v.node.version, /^22\.\d+\.\d+$/);
  assert.match(v.node.sha256["linux-arm64"], /^[0-9a-f]{64}$/);
  assert.match(v.claude, /^\d+\.\d+\.\d+$/);
  assert.match(v.codex, /^\d+\.\d+\.\d+$/);
});

test("lab.mjs makes cells only through Adytum, open, behind the lab's wall, on its network, and roots only by exec --root", () => {
  const src = fs.readFileSync(lab("lab.mjs"), "utf8");
  assert.ok(!/["'`]limactl["'`],\s*\[["'`](create|clone|start|stop|delete|shell|edit)/.test(src), "no limactl lifecycle calls");
  assert.ok(!/\bssh\b["'`]/.test(src) && !/ssh\.config/.test(src), "no SSH of its own");
  assert.match(src, /"create", b\.cell, "--image", b\.image, "--wall", WALL, "--network", NETWORK, "--cpus", String\(SIZE\.cpus\), "--memory", String\(SIZE\.memoryMib\), "--disk", String\(SIZE\.diskGib\)/);
  assert.ok(!/--sealed/.test(src), "the lab's cells reach the internet");
  assert.ok(!/sudo -S|password/.test(src), "no sudo password");
  assert.match(src, /\["exec", "--root", cell, "--", "bash", "-c", script\]/);
});

test("guest.sh's root steps: the build's tools, linger for the lab user, the time zone, a fresh machine id per clone", { skip: !bash && "Bash is required" }, () => {
  const g = fs.readFileSync(lab("guest.sh"), "utf8");
  assert.match(g, /^rootsetup\(\) \{$/m);
  assert.match(g, /loginctl enable-linger "\$LAB_USER"/);
  assert.match(g, /timedatectl set-timezone "\$ZONE"/);
  assert.match(g, /truncate -s 0 \/etc\/machine-id/);
  // systemctl --user under adytum exec, which starts no login session.
  assert.match(g, /^export XDG_RUNTIME_DIR="\/run\/user\/\$\(id -u\)"$/m);
  // The code comes as a bundle; on the checked-out branch the files follow.
  assert.match(g, /fetch -q --update-head-ok "\$BUNDLE" "\+\$SHA:refs\/heads\/\$BRANCH"/);
});
test("the made-up repos: atlas-api on every host with one remote, the rest on one host, Linux edge cases", { skip: !bash && "Bash is required" }, () => {
  const paths = (host) => reposFor(host).map((r) => r.path);
  assert.deepEqual(paths("vm1"), ["atlas-api", "atlas-web", "labs", "labs/geofence", "Café Zones", "atlas-kit"]);
  assert.deepEqual(paths("vm2"), ["atlas-api", "ledger", "docs", "Café Zones", "atlas-kit"]);
  assert.deepEqual(paths("mac1"), ["atlas-api", "pathfinder"]);
  assert.throws(() => reposScript("vm9"), /no repos/);
  // The demo world's remotes, and only atlas-api's and atlas-web's (on p1 and p3 too, for the peers' networks check) on more than one host.
  const remotes = Object.fromEntries(REPOS.filter((r) => r.remote).map((r) => [r.path, r.remote]));
  assert.equal(remotes["atlas-api"], "https://github.com/atlas-co/atlas-api.git");
  assert.equal(remotes.ledger, "https://github.com/nova-dev/ledger.git");
  assert.equal(remotes["labs/geofence"], "https://github.com/orbitworks/geofence.git");
  assert.deepEqual(REPOS.filter((r) => r.remote && r.hosts.length > 1).map((r) => r.path), ["atlas-api", "atlas-web"]);
  assert.deepEqual(paths("p1"), ["atlas-api", "atlas-web"]);
  assert.deepEqual(paths("p3"), ["atlas-api", "atlas-web"]);
  assert.deepEqual(paths("p2"), ["atlas-api"]);
  for (const r of REPOS) for (const c of r.commits ?? []) assert.match(c[0], /^\d{4}-\d\d-\d\dT\d\d:\d\d:\d\dZ$/, `${r.path}'s dates are fixed`);
  assert.equal(runBash( ["-n"], { input: reposScript("vm1") }).status, 0);
});


// ---------- the transport checks ----------

// Synthetic subject lists for builds with different transport capabilities.
const BEFORE = ["feat(net): the xenonet-net/2 envelope", "feat(log): relays, mailboxes and rekey chain ops; AddressRecord", "feat(net): Dial, the iroh endpoint and admission", "test(net): the turmoil harness"];
const CAPABILITIES = ["feat(net): link/2: hello, kept/loose/live streams, Want/Ack", "feat(net): fetch from any holder", "feat(net): mailboxes and Held receipts", "feat(net)!: several networks per machine", "feat(net): self-hosted relays: your own CA, listed relays only, doctor rows"];

test("a transport check waits on the capabilities it needs, found by their subjects", () => {
  assert.deepEqual(missing(Object.keys(LANDS), BEFORE), ["link/2", "holders", "mailboxes", "networks", "own relays"]);
  assert.deepEqual(missing(Object.keys(LANDS), [...BEFORE, ...CAPABILITIES]), []);
  assert.deepEqual(missing(["link/2"], ["docs: link/2 in the plan", "feat(net): link/2"]), [], "a feat(net) commit lands it");
  assert.deepEqual(missing(["mailboxes"], ["docs(net): mailboxes"]), ["mailboxes"], "only a feat(net) commit lands a piece");
  assert.equal(new Set(Object.values(LANDS).map((l) => l.subject.source)).size, Object.keys(LANDS).length);
});

test("the transport checks: LAN, relays and networks, each saying what it needs and changes", () => {
  const ids = CHECKS.map((c) => c.id);
  assert.deepEqual(ids, ["lan-udp", "lan-multicast", "mdns", "lan-message", ...RELAY_CHECKS, "mailbox", "gap", "skew", "networks", "restore"]);
  for (const c of CHECKS) {
    for (const n of c.needs) assert.ok(LANDS[n], `${c.id} needs ${n}`);
    assert.ok(c.what && c.changes && typeof c.run === "function", c.id);
    // Every check past the LAN's own needs a network, which is the owner's
    // to make, and names what an agent looks at instead.
    if (!/^(lan-udp|lan-multicast)$/.test(c.id)) assert.ok(c.owner?.includes(OWNER.join) && c.standIn, c.id);
  }
  const by = Object.fromEntries(CHECKS.map((c) => [c.id, c.needs]));
  assert.deepEqual(by.mailbox, ["link/2", "mailboxes"]);
  assert.deepEqual(by.gap, ["link/2", "holders"]);
  assert.deepEqual(by.networks, ["link/2", "networks"]);
  assert.deepEqual(by.restore, [], "a restore's new incarnation is in this build");
  for (const id of RELAY_CHECKS) assert.deepEqual(by[id], ["link/2", "own relays"], id);
  // No check opens a macOS window, so none waits to be named.
  assert.deepEqual(CHECKS.filter((c) => c.optIn).map((c) => c.id), []);
});

// A made-up lab that answers each check as it should: two VMs in one
// network (and vm1 in a second one), stand-ins whose messages and handoffs
// arrive, and the firewall, clock and relay the checks change.
function fakeLab({ subjects = [...BEFORE, ...CAPABILITIES], network = true, relays = true } = {}) {
  const sent = new Map();
  const goals = new Set();
  const lab = { nft: {}, clock: 0, off: new Set(), bytes: 0, own: [], ca: [], away: new Set() };
  const urls = { a: "https://192.168.64.2:3443", b: "https://192.168.64.2:4443", elsewhere: "https://192.168.64.2:5443" };
  const home = () => [urls.a, urls.b].find((u) => !lab.off.has(u)) ?? null;
  const host = (id, me) => ({ id, online: !lab.away.has(id), found: ["mdns"], path: lab.nft[me] ? "relay" : "direct", skewMs: id === "vm2" ? lab.clock : 0 });
  const n2 = (me) => ({ id: "net-2", name: "lab", hosts: [host("mac", me), host("vm1", me), host("vm2", me)], relays: relays ? [`${urls.a}/`, urls.b] : [], mailboxes: ["mac"], frozen: [] });
  const n1 = (me) => ({ id: "net-1", name: "N1", hosts: [host("mac", me), host("vm1", me)], relays: [], mailboxes: [], frozen: [] });
  const standin = async (vm, o) =>
    (o.calls ?? []).map((c) => {
      const at = Date.now();
      let text = "";
      if (c.name === "send") sent.set(c.arguments.to, c.arguments.text);
      if (c.name === "handoff" && c.arguments?.goal) goals.add(c.arguments.goal);
      // Another machine's session is listed by an agent id and its machine.
      if (c.name === "inbox") text = sent.get(o.session) ?? sent.get(`agt_${vm}`) ?? "";
      if (c.name === "handoff" && c.until) text = goals.has(c.until) ? c.until : "";
      if (c.name === "peers") text = c.until ? JSON.stringify([{ id: `agt_${c.until.match(/"host": "(\w+)"/)?.[1]}`, host: c.until.match(/"host": "(\w+)"/)?.[1] }], null, 2) : "";
      return { name: c.name, at, done: at + 5, error: false, found: c.until ? text.includes(c.until) : undefined, text };
    });
  return {
    lab,
    both: true,
    lanDev: "eth0",
    hostAddr: async () => ["192.168.104.2"],
    sleep: async () => {},
    session: () => `s-${Math.random().toString(16).slice(2)}`,
    subjects: async () => subjects,
    state: async (vm) => (network ? { networks: vm === "vm1" ? [n1(vm), n2(vm)] : [n2(vm)], self: { id: vm, hlcAheadMs: Math.min(lab.clock, 300000) }, relaysHere: { url: `${home()}/` } } : { network: null, hosts: [] }),
    standin,
    standinLater: (vm, o) => ({ ready: Promise.resolve(), done: new Promise((r) => setImmediate(() => r(standin(vm, o)))) }),
    lanAddrs: async (vm) => (vm === "vm1" ? ["192.168.64.2", "fe80::1"] : ["192.168.64.3"]),
    nft: async (vm, text) => (lab.nft[vm] = text),
    cut: async (vm, allow) => (lab.nft[vm] = allow ? `cut but for ${allow.join(",")}` : null),
    clock: async (vm, offset) => (lab.clock = offset ?? 0),
    down: async (vm) => lab.away.add(vm),
    up: async (vm) => lab.away.delete(vm),
    service: async () => {},
    snapshot: async () => {},
    relay: async (vm, name) => (lab.off.delete(urls[name]), urls[name]),
    relayOff: async (vm, name) => {
      for (const [n, u] of Object.entries(urls)) if (!name || n === name) lab.off.add(u);
    },
    relayMetrics: async (vm, name) => `# HELP\nrelayserver_bytes_recv_total ${(lab.bytes += 100)}\nrelayserver_unique_client_keys_total ${name === "elsewhere" ? lab.own.length : 2}\n`,
    trustCa: async (vms) => lab.ca.push(...vms),
    ownRelay: async (vm, u, add) => (lab.own = add ? [u] : []),
    capture: async (vm, verb) => (verb === "start" ? true : { bytes: 4096, found: false }),
    doctor: async () =>
      JSON.stringify({
        results: [
          { id: "network.clock", title: "This computer's clock is close", detail: "vm2 is 6 min ahead" },
          ...[urls.a, urls.b].map((u) => ({ id: `network.relay.${u.slice(8)}`, title: `The relay ${u} answers`, ...(lab.off.has(u) ? { status: "warn", detail: `${u} doesn't answer at 192.168.64.2: refused` } : { status: "ok", detail: "listed by lab; 2 ms away; TLS valid, a certificate from a CA you added (relay-ca.pem); iroh-relay 1.4.1" }) })),
        ],
      }),
    logs: async () => "vm1 holds more of this machine's feed than it has: its store was restored, so it writes from a new incarnation",
    udp: async () => true,
  };
}

test("every transport check passes on a lab that behaves, and puts back what it changed", async () => {
  for (const c of CHECKS) {
    const ctx = fakeLab();
    const r = await runCheck(c, ctx);
    assert.equal(r.status, "ok", `${c.id}: ${r.detail}`);
    assert.deepEqual(Object.values(ctx.lab.nft).filter(Boolean), [], `${c.id} heals the firewall`);
    assert.equal(ctx.lab.clock, 0, `${c.id} puts the clock back`);
  }
});

test("a transport check skips without both VMs, waits on missing code, and asks the owner for a network", async () => {
  const restore = CHECKS.find((c) => c.id === "restore");
  const skip = await runCheck(CHECKS.find((c) => c.id === "mdns"), { ...fakeLab({ subjects: BEFORE }), both: false });
  assert.equal(skip.status, "skip");
  assert.match(skip.detail, /needs vm1 and vm2 running; this checkout waits on link\/2/);
  const wait = await runCheck(CHECKS.find((c) => c.id === "gap"), fakeLab({ subjects: BEFORE }));
  assert.deepEqual(wait, { status: "wait", detail: "not in this build yet: waits on link/2, holders" });
  // No network yet: what the owner runs, never a failure.
  assert.deepEqual(await runCheck(restore, fakeLab({ network: false })), { status: "owner", detail: OWNER.join });
  for (const id of RELAY_CHECKS) {
    const ctx = fakeLab({ relays: false });
    const noRelay = await runCheck(CHECKS.find((c) => c.id === id), ctx);
    assert.equal(noRelay.status, "owner", id);
    assert.match(noRelay.detail, /add https:\/\/192\.168\.64\.2:3443 and https:\/\/192\.168\.64\.2:4443 .* as relays/, id);
    assert.deepEqual(ctx.lab.ca, ["vm1", "vm2"], `${id} has both VMs trust the lab's CA`);
    assert.equal(ctx.lab.off.size, 3, `${id} stops the relays it started`);
  }
  // A check that throws fails, with why.
  const boom = async () => {
    throw new Error("boom");
  };
  assert.deepEqual(await runCheck({ ...restore, run: boom }, fakeLab()), { status: "FAIL", detail: "boom" });
});

test("the relay checks fail when the relay sees plaintext, an unlisted relay is used, or the doctor doesn't name a relay that's down", async () => {
  const run = (id, ctx) => runCheck(CHECKS.find((c) => c.id === id), ctx);
  const clear = fakeLab();
  clear.capture = async (vm, verb) => (verb === "start" ? true : { bytes: 4096, found: true });
  assert.match((await run("relay-sealed", clear)).detail, /in the clear/);
  const noDump = fakeLab();
  noDump.capture = async () => false;
  assert.deepEqual(await run("relay-sealed", noDump), { status: "owner", detail: OWNER.tcpdump });
  const used = fakeLab();
  used.relayMetrics = async () => "relayserver_unique_client_keys_total 2\nrelayserver_bytes_recv_total 5\n";
  assert.match((await run("relay-unlisted", used)).detail, /vm1 contacted a relay its network doesn't list/);
  assert.deepEqual(used.lab.own, [], "vm2's own relay is taken out again");
  const quiet = fakeLab();
  const doctor = quiet.doctor;
  quiet.doctor = async () => JSON.stringify({ results: JSON.parse(await doctor()).results.map((r) => ({ ...r, status: "ok" })) });
  assert.match((await run("relay-down", quiet)).detail, /doesn't name https:\/\/192\.168\.64\.2:3443 as down/);
  assert.equal(metric("relayserver_accepts_total 7", "accepts"), 7);
  assert.equal(metric("nothing", "accepts"), null);
  assert.equal(relayRow("not json", "https://x"), null);
});

test("the networks check fails when anything of N1 reaches vm2", async () => {
  const ctx = fakeLab();
  const state = ctx.state;
  ctx.state = async (vm) => (vm === "vm2" ? { ...(await state(vm)), leaked: "net-1" } : state(vm));
  const r = await runCheck(CHECKS.find((c) => c.id === "networks"), ctx);
  assert.equal(r.status, "FAIL");
  assert.match(r.detail, /N1's id/);
});

test("the checks' firewall rules: UDP to a peer dropped, or a VM cut off its LAN but for one peer", () => {
  const udp = rules({ udpTo: ["192.168.64.3", "fe80::2"] });
  assert.match(udp, /^table inet xenonet_lab_check\ndelete table inet xenonet_lab_check\n/);
  assert.match(udp, /hook output priority -10; policy accept;\n {4}ip daddr \{ 192\.168\.64\.3 \} meta l4proto udp drop\n {4}ip6 daddr \{ fe80::2 \} meta l4proto udp drop/);
  assert.match(udp, /hook input .*\n {4}ip saddr \{ 192\.168\.64\.3 \} meta l4proto udp drop/);
  const cut = rules({ isolate: "eth0", allow: ["192.168.104.1"] });
  assert.match(cut, /oifname "eth0" ip daddr \{ 192\.168\.104\.1 \} accept\n {4}oifname "eth0" drop/);
  assert.match(cut, /iifname "eth0" ip saddr \{ 192\.168\.104\.1 \} accept\n {4}iifname "eth0" drop/);
  // Both interfaces at once, keeping the gateway that carries the Mac's SSH.
  const both = rules({ isolate: ["eth0", "lima0"], allow: ["192.168.104.2", "192.168.104.1"] });
  assert.match(both, /oifname \{ "eth0", "lima0" \} ip daddr \{ 192\.168\.104\.2, 192\.168\.104\.1 \} accept\n {4}oifname \{ "eth0", "lima0" \} drop/);
  assert.match(both, /iifname \{ "eth0", "lima0" \} drop/);
  assert.match(rules({ isolate: "eth0" }), /oifname "eth0" drop/);
  assert.throws(() => rules({ udpTo: ["1.2.3.4; drop"] }), /not an address/);
  assert.throws(() => rules({ isolate: "eth0 drop" }), /not an interface/);
  assert.throws(() => rules({ isolate: ["eth0", "lima0; drop"] }), /not an interface/);
  assert.throws(() => rules({}), /no rules/);
});

test("lan-multicast: a datagram that crosses is ok, and one that can't on user-v2 is the owner's to fix, never a failure", async () => {
  const check = CHECKS.find((c) => c.id === "lan-multicast");
  assert.equal((await runCheck(check, { ...fakeLab({}), udp: async () => true })).status, "ok");
  const r = await runCheck(check, { ...fakeLab({}), udp: async () => false });
  assert.equal(r.status, "owner");
  assert.match(r.detail, /multicast doesn't cross Lima's user-v2 switch/);
});

test("a VM's networks and addresses, as its XenoNet and ip give them", () => {
  const before = { network: { id: "n", name: "lab" }, hosts: [{ id: "vm1" }, { id: "vm2" }] };
  assert.deepEqual(networksOf(before).map((n) => [n.id, n.hosts.length]), [["n", 2]]);
  assert.deepEqual(networksOf({ network: null, hosts: [] }), []);
  assert.deepEqual(networksOf({ networks: [{ id: "a", hosts: [] }, { id: "b", hosts: [] }] }).map((n) => n.id), ["a", "b"]);
  assert.equal(sharedNetwork(before, before).id, "n");
  assert.equal(sharedNetwork(before, { network: { id: "other" }, hosts: [{ id: "vm1" }, { id: "vm2" }] }), null);
  const ip = JSON.stringify([{ ifname: "lima0", addr_info: [{ family: "inet", local: "192.168.64.3" }, { family: "inet6", local: "fe80::5054:ff:fe12:3456" }] }]);
  assert.deepEqual(addrsOf(ip), ["192.168.64.3", "fe80::5054:ff:fe12:3456"]);
  assert.deepEqual(addrsOf("not json"), []);
});

test("guest.sh parses, and so does each Node script it runs in a VM", { skip: !bash && "Bash is required" }, () => {
  const text = fs.readFileSync(lab("guest.sh"), "utf8");
  assert.equal(runBash(["-n"], { input: guestScript("standin", { SESSION: "s", PROJECT: "atlas-api", CALLS: "[]" }, text) }).status, 0);
  const scripts = [...text.matchAll(/node - <<'EOF'\n([\s\S]*?)\nEOF\n/g)].map((m) => m[1]);
  assert.equal(scripts.length, 3, "standin, udpsend and udplisten");
  const dir = tmp();
  scripts.forEach((s, i) => {
    const file = path.join(dir, `guest-${i}.cjs`);
    fs.writeFileSync(file, s);
    const r = spawnSync(process.execPath, ["--check", file], { encoding: "utf8" });
    assert.equal(r.status, 0, r.stderr);
  });
  // The steps lab.mjs runs, as it names them, are all there.
  const src = fs.readFileSync(lab("lab.mjs"), "utf8");
  const steps = new Set([...src.matchAll(/\b(?:guest|rootStep|later|g|lines|mustStep|peerStep)\((?:[^,()]|\([^()]*\))+, "([a-z]+)"/g)].map((m) => m[1]));
  for (const step of ["vm", "facts", "receive", "have", "rootsetup", "zone", "rootseal", "standin", "udplisten", "startreal", "peerinit", "peerstart", "peernew", "peerfacts", "peersha"]) assert.ok(steps.has(step), `lab.mjs runs ${step}`);
  for (const step of steps) assert.match(text, new RegExp(`^${step}\\(\\) \\{`, "m"), step);
  assert.ok(!/authorized_keys\.new|hosts self|relay --port/.test(text), "nothing of the retired SSH hosts");
  assert.ok(!/iroh-relay"? --dev/.test(text), "the lab's relays are real ones, with TLS, never --dev");
});

// ---------- Xenolith in the lab ----------

test("the lab and CI build the same standalone Xenolith revision", () => {
  const ci = fs.readFileSync(path.join(root, ".github/workflows/ci.yml"), "utf8");
  const lab = fs.readFileSync(path.join(root, "scripts/lab/xenolith.sh"), "utf8");
  const revision = ci.match(/repository: willctl\/xenolith\s+ref: ([0-9a-f]{40})\s/)?.[1];
  assert.ok(revision, "CI pins the standalone checkout");
  assert.equal(lab.match(/^  head=([0-9a-f]{40})$/m)?.[1], revision);
});

// The subjects of the commits on main that land Xenolith's pieces, and the one the grant's
// minting will need (not built yet).
const XLANDED = ["feat(xenolith): upgrade gate", "feat(xenolith): sync/2 on Xenolith's own endpoint", "feat(xenolith): join/1 replaces pairing", "feat(xenolith): fetch the curator's feed from any member holding it", "feat(xenolith,service): shared mode over the forward"];
const XGRANT = "feat(service): mint Xenolith's grant in the window";

test("a Xenolith check waits on the commits it needs, found by their subjects, the grant's minting among them", () => {
  assert.deepEqual(xmissing(Object.keys(XLANDS), XLANDED), ["Xenolith's grant"]);
  assert.deepEqual(xmissing(Object.keys(XLANDS), [...XLANDED, XGRANT]), []);
  assert.deepEqual(xmissing(Object.keys(XLANDS), ["docs(xenolith): sync/2 and join/1, the upgrade, holders, shared mode", "feat(net): link/2"]), Object.keys(XLANDS), "only a feat commit lands a piece");
  assert.deepEqual(xmissing(["shared mode"], ["feat(service): shared mode for XenoNet"]), ["shared mode"], "shared mode is Xenolith's");
});

test("the Xenolith checks: each names its VMs, what it needs, the owner's step, an agent's stand-in and what it changes", () => {
  const ids = XCHECKS.map((c) => c.id);
  assert.deepEqual(ids, ["xenolith-join", "xenolith-notes", "xenolith-offline", "xenolith-holder", "xenolith-shared", "xenolith-rehearsal"]);
  assert.deepEqual(ids.filter((id) => CHECKS.some((c) => c.id === id)), [], "--only can name either kind");
  for (const c of XCHECKS) {
    assert.ok(c.what && c.changes && c.owner && c.standIn && typeof c.run === "function", c.id);
    for (const n of c.needs) assert.ok(XLANDS[n], `${c.id} needs ${n}`);
    for (const vm of c.vms) assert.ok(NAMES[vm], `${c.id} runs in ${vm}`);
  }
  const by = Object.fromEntries(XCHECKS.map((c) => [c.id, c]));
  assert.deepEqual(by["xenolith-holder"].vms, ["vm1", "vm2", "vm3"]);
  assert.deepEqual(by["xenolith-rehearsal"].vms, ["vm1"], "1.x serves on 127.0.0.1 only, so both 1.x Xenoliths are in vm1");
  assert.ok(by["xenolith-shared"].needs.includes("Xenolith's grant"));
  assert.match(XOWNER.old, /git fetch origin tag xenolith-v1\.10\.0/);
});

// A made-up lab of Xenoliths in vm1, vm2 and vm3 that behaves as sync/2 does: a member running
// beside a running curator holds the curator's pages and sends its notes, stamped as its key; with
// the curator stopped, a member takes the pages another running member holds.
function fakeXenolith({ subjects = [...XLANDED, XGRANT], vm3 = true, running = {}, network = true, attached = true, shared = true, tag = true, ...o } = {}) {
  let now = 0;
  const vms = ["vm1", "vm2", ...(vm3 ? ["vm3"] : [])];
  const at = Object.fromEntries(vms.map((vm) => [vm, { made: false, up: false, files: new Map(), held: new Map(), outbox: [], member: false, level: null, wasDown: false }]));
  const lab = { at, invites: new Map(), founded: false, notes: 0, codeInArgs: false, resets: 0 };
  const dir = `spaces/${SPACE.replace(":", "/")}`;
  const members = () => vms.filter((v) => v !== "vm1" && at[v].member);
  const sync = () => {
    const cur = at.vm1;
    if (cur.up && lab.founded) {
      const pages = [...cur.files].filter(([k]) => k.startsWith(`${dir}/pages/`));
      for (const m of members()) {
        if (!at[m].up || o.noSync || (o.noCatchUp && at[m].wasDown)) continue;
        at[m].held = new Map(pages);
        for (const [k, v] of pages) at[m].files.set(k, v);
        for (const t of at[m].outbox.splice(0)) cur.files.set(`${dir}/inbox/n-${++lab.notes}.md`, `---\ntitle: ${t}\ntransport: sync\nby: "key:k-${m}"\nsource: ${o.stamp ?? "agent"}\n---\n${t}\n`);
      }
    } else if (!o.withhold) {
      for (const m of members())
        for (const h of members())
          if (h !== m && at[m].up && at[h].up) for (const [k, v] of at[h].held) if (at[m].files.get(k) !== v) (at[m].files.set(k, v), at[m].held.set(k, v));
    }
  };
  const status = (vm) => {
    const a = at[vm];
    const curated = [{ id: "spc_lab", address: SPACE, role: "curator", curator: "k-vm1", members: members().map((m) => ({ key: `k-${m}`, endpoint: o.wrongEndpoint && m === "vm2" ? "e-other" : `e-${m}`, level: at[m].level, connected: at[m].up })), networks: shared ? [{ network: "net-2", level: "read" }] : [] }];
    const followed = a.member || (vm !== "vm1" && attached && shared) ? [{ id: "spc_lab", address: SPACE, role: "member", curator: "k-vm1" }] : [];
    return { key: `k-${vm}`, endpointId: `e-${vm}`, spaces: vm === "vm1" ? (lab.founded ? curated : []) : followed, xenonet: { mode: attached ? "attached" : "waiting", peers: vm === "vm1" ? [] : [{ key: "k-vm1", machine: "vm1", connected: true }] } };
  };
  const cli = async (vm, name, args, input = "") => {
    assert.equal(name, NAMES[vm]);
    const a = at[vm];
    if (!a.made || !a.up) return { code: 1, out: "", err: "xenolith sync: The Xenolith service on port 41234 is not answering (refused). Start it, then try again." };
    sync();
    if ([...lab.invites.values()].some((i) => args.includes(i.code))) lab.codeInArgs = true;
    if (args[0] === "sync") return { code: 0, out: JSON.stringify({ sync: status(vm) }), err: "" };
    if (args[0] === "invite") {
      if (o.inviteRefused) return { code: 1, out: "", err: "xenolith sync: No running Xenolith service has left an owner key you can read (~/x). Start the service, then try again." };
      const invite = `xlj1_${lab.invites.size}`;
      const code = `C0DE-${lab.invites.size}-XYZW`;
      lab.invites.set(invite, { code, level: args[3], used: false });
      return { code: 0, out: JSON.stringify({ invite, code, level: args[3], offer: { spaces: [{ space: "spc_lab", address: SPACE }] } }), err: "" };
    }
    if (args[0] === "join") {
      const inv = lab.invites.get(args[1]);
      if (o.joinRefused || !inv || inv.used || input.trim() !== inv.code) return { code: 1, out: "", err: "xenolith sync: the code doesn't match the invite: 4 tries left (wrong-code)" };
      if (args[3] !== "192.168.64.2:47851") return { code: 1, out: "", err: `xenolith sync: couldn't reach ${args[3]}` };
      Object.assign(inv, { used: true });
      Object.assign(a, { member: true, level: inv.level });
      sync();
      return { code: 0, out: JSON.stringify({ followed: [{ space: "spc_lab", address: SPACE }], level: inv.level }), err: "" };
    }
    if (args[0] === "note") {
      if (!a.member) return { code: 1, out: "", err: `xenolith note: No space "${SPACE}" here.` };
      a.outbox.push(args[1]);
      sync();
      return { code: 0, out: "{}", err: "" };
    }
    return { code: 2, out: "", err: "usage" };
  };
  const x = {
    hasRef: async (ref) => tag && ref === OLD_TAG,
    build: async (vm) => (o.buildFails === vm ? { ok: false, why: "error: linking with `cc` failed" } : { ok: true }),
    reset: async (vm, name, { space, page } = {}) => {
      lab.resets++;
      Object.assign(at[vm], { made: true, up: true, files: new Map(), held: new Map(), outbox: [], member: false, level: null, wasDown: false });
      if (vm === "vm1") {
        lab.founded = Boolean(space);
        if (space) at.vm1.files.set(`${dir}/pages/lab.md`, page);
      }
    },
    start: async (vm) => {
      if (at[vm].made) at[vm].up = true;
      sync();
    },
    stop: async (vm) => Object.assign(at[vm], { up: false, wasDown: true }),
    cli,
    read: async (vm, name, rel) => (sync(), at[vm].files.get(folderPath(rel)) ?? null),
    write: async (vm, name, rel, text) => (at[vm].files.set(folderPath(rel), text), sync()),
    find: async (vm, name, rel, needle) => (sync(), [...at[vm].files].filter(([k, v]) => k.startsWith(`${rel}/`) && v.includes(needle)).map(([, v]) => v)),
    old: async () => (o.oldFails ? { ok: false, why: "error[E0599]: no method" } : { ok: true }),
    rehearse: async () => o.rehearsal ?? REHEARSAL.map((s) => `stage=${s} ok ${s} went as planned`).join("\n"),
  };
  return {
    lab,
    now: () => now,
    sleep: async (ms) => {
      now += ms;
    },
    has: (vm) => vms.includes(vm) && (running[vm] ?? true),
    subjects: async () => subjects,
    lanAddrs: async (vm) => (vm === "vm1" ? ["fe80::1", "192.168.64.2"] : ["192.168.64.3"]),
    state: async () => (network ? { networks: [{ id: "net-2", hosts: [{ id: "vm1" }, { id: "vm2" }] }] } : { network: null, hosts: [] }),
    x,
  };
}

const xcheck = (id) => XCHECKS.find((c) => c.id === id);

test("every Xenolith check passes on a lab that behaves; the code never goes into an argument, and what a check stops it starts again", async () => {
  for (const c of XCHECKS) {
    const ctx = fakeXenolith();
    const r = await runXCheck(c, ctx);
    assert.equal(r.status, "ok", `${c.id}: ${r.detail}`);
    assert.equal(ctx.lab.codeInArgs, false, `${c.id}: the join's code went on stdin`);
    for (const vm of ["vm1", "vm2", "vm3"]) if (ctx.lab.at[vm].made) assert.equal(ctx.lab.at[vm].up, true, `${c.id} leaves ${vm}'s Xenolith running`);
  }
  // In one run, the later checks use the join the first made.
  const ctx = fakeXenolith();
  for (const id of ["xenolith-join", "xenolith-notes", "xenolith-offline"]) assert.equal((await runXCheck(xcheck(id), ctx)).status, "ok", id);
  assert.equal(ctx.lab.invites.size, 1, "one invite for the run");
  assert.equal(ctx.lab.resets, 2, "vm1 and vm2 made once");
});

test("a Xenolith check skips without its VMs, waits on missing code, and says what the owner runs", async () => {
  const skip = await runXCheck(xcheck("xenolith-join"), fakeXenolith({ running: { vm2: false }, subjects: XLANDED.slice(0, 1) }));
  assert.equal(skip.status, "skip");
  assert.match(skip.detail, /^needs vm1 and vm2 running; this checkout waits on sync\/2, join\/1$/);
  assert.deepEqual(await runXCheck(xcheck("xenolith-holder"), fakeXenolith({ vm3: false, subjects: XLANDED })), { status: "skip", detail: "the lab has no vm3 running" });
  // The rehearsal needs vm1 alone.
  assert.equal((await runXCheck(xcheck("xenolith-rehearsal"), fakeXenolith({ running: { vm2: false } }))).status, "ok");
  // Shared mode waits on the grant's minting, which main hasn't built.
  assert.deepEqual(await runXCheck(xcheck("xenolith-shared"), fakeXenolith({ subjects: XLANDED })), { status: "wait", detail: "not in this build yet: waits on Xenolith's grant" });
  const shared = (o) => runXCheck(xcheck("xenolith-shared"), fakeXenolith(o));
  assert.deepEqual(await shared({ network: false }), { status: "owner", detail: OWNER.join });
  const detached = await shared({ attached: false });
  assert.equal(detached.status, "owner");
  assert.match(detached.detail, /^give the Xenolith in vm1 and in vm2 its grant .*\(not attached: vm1, vm2\)$/);
  assert.deepEqual(await shared({ shared: false }), { status: "owner", detail: XOWNER.share });
  // The invite needs the owner key the service left: without it, the owner's own steps.
  assert.deepEqual(await runXCheck(xcheck("xenolith-join"), fakeXenolith({ inviteRefused: true })), { status: "owner", detail: XOWNER.join });
  assert.match(XOWNER.join, /invite project:atlas-api --level write; in vm2, .* join <the invite> --at <vm1's LAN address>:47851, and type the code/);
  // No 1.10.0 here: how to get it.
  assert.deepEqual(await runXCheck(xcheck("xenolith-rehearsal"), fakeXenolith({ tag: false })), { status: "owner", detail: XOWNER.old });
  // A check that throws fails, with why.
  const ctx = fakeXenolith();
  ctx.x.reset = async () => {
    throw new Error("vm1: the lab Xenolith curator didn't start (Xenolith curator didn't answer in 30 s)");
  };
  assert.deepEqual(await runXCheck(xcheck("xenolith-join"), ctx), { status: "FAIL", detail: "vm1: the lab Xenolith curator didn't start (Xenolith curator didn't answer in 30 s)" });
});

test("the Xenolith checks fail when a build, a join, sync, a note's stamp, a catch-up or a holder goes wrong", async () => {
  const run = async (id, o) => runXCheck(xcheck(id), fakeXenolith(o));
  assert.deepEqual(await run("xenolith-join", { buildFails: "vm2" }), { status: "FAIL", detail: "vm2: Xenolith didn't build (error: linking with `cc` failed)" });
  assert.deepEqual(await run("xenolith-join", { joinRefused: true }), { status: "FAIL", detail: "vm2's join was refused: xenolith sync: the code doesn't match the invite: 4 tries left (wrong-code)" });
  assert.deepEqual(await run("xenolith-join", { noSync: true }), { status: "FAIL", detail: "vm1's page didn't reach vm2 in 60 s" });
  assert.match((await run("xenolith-join", { wrongEndpoint: true })).detail, /names e-other at write, not vm2's endpoint at write/);
  assert.deepEqual(await run("xenolith-notes", { noSync: true }), { status: "FAIL", detail: "vm2's note didn't reach vm1's inbox in 30 s" });
  assert.deepEqual(await run("xenolith-notes", { stamp: "user" }), { status: "FAIL", detail: "a peer's note speaks as the person in vm1's inbox" });
  const behind = fakeXenolith({ noCatchUp: true });
  assert.deepEqual(await runXCheck(xcheck("xenolith-offline"), behind), { status: "FAIL", detail: "vm2 didn't catch up on vm1's page in 60 s" });
  assert.ok(behind.lab.at.vm1.up && behind.lab.at.vm2.up, "both started again");
  const withheld = fakeXenolith({ withhold: true });
  assert.deepEqual(await runXCheck(xcheck("xenolith-holder"), withheld), { status: "FAIL", detail: "vm2 didn't get the page from vm3 in 60 s with vm1 stopped" });
  assert.ok(withheld.lab.at.vm1.up && withheld.lab.at.vm2.up, "both started again");
  assert.deepEqual(await run("xenolith-rehearsal", { oldFails: true }), { status: "FAIL", detail: "vm1: Xenolith 1.10.0 didn't build (error[E0599]: no method)" });
  assert.deepEqual(await run("xenolith-rehearsal", { rehearsal: "stage=built ok 1.x 1.10.0\nstage=1x-synced ok paired\nstage=queued ok waiting\nstage=upgraded FAIL tower's queued note isn't kept with its moved-aside copy" }), { status: "FAIL", detail: "upgraded: tower's queued note isn't kept with its moved-aside copy" });
});

test("the rehearsal's verdict: every stage ok, the first FAIL, or where it stopped", () => {
  assert.deepEqual(REHEARSAL, ["built", "1x-synced", "queued", "upgraded", "rolledback", "1x-again"]);
  const all = REHEARSAL.map((s) => `stage=${s} ok ${s} done`).join("\n");
  assert.deepEqual(rehearsalVerdict(`noise\n${all}\n`), { status: "ok", detail: REHEARSAL.map((s) => `${s} done`).join("; ") });
  assert.deepEqual(rehearsalVerdict("stage=built ok b\nstage=1x-synced FAIL desk's page didn't reach tower"), { status: "FAIL", detail: "1x-synced: desk's page didn't reach tower" });
  assert.deepEqual(rehearsalVerdict("stage=built ok b\nstage=1x-synced ok s"), { status: "FAIL", detail: "the rehearsal stopped before queued, after 1x-synced" });
  assert.deepEqual(rehearsalVerdict(""), { status: "FAIL", detail: "the rehearsal stopped before built" });
});

test("Xenolith's steps in a VM: the code on stdin, paths inside the folder, 1.10.0 only when this checkout has it", async () => {
  const calls = [];
  const answers = { xread: { status: 3, stdout: "" }, xbuild: { status: 101, stdout: "", stderr: "Compiling xenolith-core\nerror: could not compile `xenolith-net`" } };
  const guest = async (vm, step, vars, opts) => (calls.push({ vm, step, vars, opts }), answers[step] ?? { status: 0, stdout: step === "xfind" ? '["a note"]' : "out", stderr: "" });
  let pushed = 0;
  const x = xenolithOps({ guest, push: async (vm, ref, branch) => (pushed++, ref === OLD_TAG && branch === "xenolith-1x" ? true : null), hasRef: async () => true });
  const r = await x.cli("vm2", "member", ["join", "xlj1_abc", "--json"], "C0DE\n");
  assert.deepEqual(r, { code: 0, out: "out", err: "" });
  const c = calls.at(-1);
  assert.deepEqual([c.step, c.vars.ARGS, c.vars.INPUT], ["xcli", '["join","xlj1_abc","--json"]', "C0DE\n"]);
  assert.equal(await x.read("vm1", "curator", "spaces/project/atlas-api/pages/lab.md"), null, "a file that isn't there");
  assert.deepEqual(await x.find("vm1", "curator", "spaces/project/atlas-api/inbox", "n"), ["a note"]);
  await x.write("vm1", "curator", "spaces/project/atlas-api/pages/x.md", "é");
  assert.equal(Buffer.from(calls.at(-1).vars.TEXT, "base64").toString("utf8"), "é");
  await x.reset("vm1", "curator", { space: SPACE, page: "p" });
  assert.deepEqual([calls.at(-1).vars.SPACE, calls.at(-1).vars.PAGE, calls.at(-1).vars.BIND], [SPACE, Buffer.from("p").toString("base64"), ""]);
  assert.deepEqual(await x.build("vm1"), { ok: false, why: "error: could not compile `xenolith-net`" });
  assert.deepEqual(await x.old("vm1"), { ok: true });
  assert.equal(pushed, 1);
  for (const bad of ["../home/runtime/owner.key", "/etc/passwd", "spaces//x", "spaces/$(id)"]) assert.throws(() => folderPath(bad), /not a path in the folder/, bad);
  await assert.rejects(x.read("vm1", "curator", "../x"), /not a path in the folder/);
  const none = xenolithOps({ guest, push: async () => null, hasRef: async () => false });
  const before = calls.length;
  assert.deepEqual(await none.old("vm1"), { ok: false, why: `no ${OLD_TAG} in this checkout` });
  assert.equal(calls.length, before, "no build without the tag");
});

test("xenolith.sh parses, so does each Node script it runs, and it has every step xenolith.mjs runs", { skip: !bash && "Bash is required" }, () => {
  const text = fs.readFileSync(lab("xenolith.sh"), "utf8");
  assert.equal(runBash(["-n"], { input: guestScript("xcli", { NAME: "member", ARGS: "[]", INPUT: "" }, text) }).status, 0);
  const scripts = [...text.matchAll(/node - [^\n]*<<'EOF'\n([\s\S]*?)\nEOF\n/g)].map((m) => m[1]);
  assert.equal(scripts.length, 1, "xfind");
  const dir = tmp();
  scripts.forEach((s, i) => {
    const file = path.join(dir, `xenolith-${i}.cjs`);
    fs.writeFileSync(file, s);
    const r = spawnSync(process.execPath, ["--check", file], { encoding: "utf8" });
    assert.equal(r.status, 0, r.stderr);
  });
  const mjs = fs.readFileSync(lab("xenolith.mjs"), "utf8");
  const steps = [...mjs.matchAll(/(?:guest|must)\(vm, "(x[a-z]+)"/g)].map((m) => m[1]);
  assert.deepEqual([...new Set(steps)].sort(), ["xbuild", "xcli", "xfind", "xold", "xread", "xrehearse", "xreset", "xstart", "xstop", "xwrite"]);
  for (const step of steps) assert.match(text, new RegExp(`^${step}\\(\\) \\{`, "m"), step);
  // A join's code never goes into an argument, and nothing here installs Xenolith or uses port 47850.
  assert.doesNotMatch(text, /pair join[^\n]*\$code|join[^\n]*"\$INPUT"/);
  assert.doesNotMatch(text, /xenolith"? install\b|47850/);
});

// ---------- the peers ----------

test("the peers: names Adytum takes, ids that are host ids, and a removal list that is names, never a pattern", () => {
  assert.deepEqual(peerIds(3), ["p1", "p2", "p3"]);
  assert.throws(() => peerIds(1), /2 to 8/);
  assert.throws(() => peerIds(9), /2 to 8/);
  for (const id of peerIds(PEERS.max)) {
    assert.match(id, HOST_ID);
    assert.ok(isPeer(id));
    assert.match(peerCell(id), /^adytum-lab-peers-p[1-8]$/);
  }
  assert.equal(isPeer("vm1"), false);
  assert.throws(() => peerCell("vm1"), /isn't a peer/);
  assert.equal(PEER_CELLS.length, PEERS.max + 1);
  assert.ok(PEER_CELLS.every((n) => n.startsWith("adytum-lab-peers")), "only the peers' names");
  assert.ok(PEER_CELLS.indexOf(PEERS.cell) === PEER_CELLS.length - 1, "its containers go before it");
  assert.ok(!LAB_CELLS.some((n) => PEER_CELLS.includes(n)), "teardown leaves the peers to `peers rm`");
  assert.match(PEERS.network, /^net-[a-z0-9-]+$/);
  // Images are pinned by digest, as Adytum requires.
  for (const ref of [PEERS.image, PEERS.build]) assert.match(ref, /^docker\.io\/library\/[a-z]+:[\w.-]+@sha256:[0-9a-f]{64}$/);
  // A run lasts at least the hour the throwaway gate clamps to.
  assert.ok(PEERS.hours >= 1);
  assert.ok(PEER_RUNTIME.startsWith(PEERS.stateDir));
  assert.equal(reposFor("p2").map((r) => r.path).join(), "atlas-api");
});

test("lab.mjs removes the peers' cells by their names and builds them only through Adytum, open, behind the lab's wall", () => {
  const src = fs.readFileSync(lab("lab.mjs"), "utf8");
  assert.match(src, /"create", PEERS\.cell, "--containers", "--wall", WALL/);
  assert.match(src, /"--kind", "container", "--image", PEERS\.image, "--parent", PEERS\.cell, "--runtime", PEERS\.runtime, "--network", PEERS\.network/);
  assert.match(src, /const present = PEER_CELLS\.filter\(\(n\) => all\[n\]\);/);
  assert.ok(!/--sealed/.test(src), "the peers reach the internet");
  assert.equal(PEERS.runtime, "runc", "gVisor leaves a container on a named network no loopback, which XenoNet's API listens on");
});

test("the peers run every check that needs only a network, and the one that needs root stays the owner's", () => {
  assert.deepEqual(PEER_CHECKS, ["mdns", "lan-message", "relay", "relay-sealed", "relay-unlisted", "relay-down", "mailbox", "gap", "networks", "restore"]);
  assert.deepEqual(Object.keys(PEER_OWNER), ["skew"]);
  const ids = CHECKS.map((c) => c.id);
  for (const id of PEER_CHECKS) assert.ok(ids.includes(id), id);
  // Every other check has a reason, except the LAN's two, which are a VM's.
  for (const id of ids.filter((i) => !PEER_CHECKS.includes(i) && !/^lan-/.test(i))) assert.ok(PEER_OWNER[id], `${id} says what it waits on`);
  assert.match(PEER_OWNER.skew, /no capabilities, so no clock to set/);
});

test("the checks run across any pair: a made-up lab of peers passes mdns, lan-message, gap and restore, and says p1 and p2", async () => {
  for (const id of ["mdns", "lan-message", "gap", "restore"]) {
    const ctx = { ...fakeLab(), pair: ["p1", "p2"], joinHint: OWNER.peersJoin };
    const host = (h) => ({ id: h, online: true, found: ["mdns"], path: "direct" });
    ctx.state = async () => ({ networks: [{ id: "n", name: "peers", hosts: [host("p1"), host("p2"), host("p3")], frozen: [] }], self: { id: "p1" } });
    const cuts = [];
    ctx.cut = async (vm, allow) => cuts.push([vm, allow]);
    const r = await runCheck(CHECKS.find((c) => c.id === id), ctx);
    assert.equal(r.status, "ok", `${id}: ${r.detail}`);
    if (id === "gap") assert.deepEqual(cuts, [["p2", []], ["p2", ["p1"]], ["p2", null]], "p2 is cut, p1 alone let back, then everything put back");
  }
  // Not formed yet: what forms it, not the owner's join.
  const bare = { ...fakeLab({ network: false }), pair: ["p1", "p2"], joinHint: OWNER.peersJoin };
  assert.deepEqual(await runCheck(CHECKS.find((c) => c.id === "mdns"), bare), { status: "owner", detail: OWNER.peersJoin });
  const down = await runCheck(CHECKS.find((c) => c.id === "mdns"), { ...bare, both: false });
  assert.match(down.detail, /^needs p1 and p2 running/);
});

// The peers' lab with relays in the cell, which adds what the relay,
// mailbox and networks checks need through `provide` and takes it out again.
function fakePeers() {
  const ctx = { ...fakeLab(), pair: ["p1", "p2"], third: "p3", relayHost: "cell", joinHint: OWNER.peersJoin };
  const world = { relays: [], mailboxes: [], n1: false, did: [] };
  const urls = ["https://10.4.1.1:3443", "https://10.4.1.1:4443", "https://10.4.1.1:5443"];
  const host = (id, me) => ({ id, online: !ctx.lab.away.has(id), found: ["mdns"], path: ctx.lab.nft[me] ? "relay" : "direct", skewMs: 0 });
  const hosts = (me) => ["p1", "p2", "p3"].map((h) => host(h, me));
  ctx.state = async (vm) => ({
    networks: [
      { id: "n2", name: "peers", hosts: hosts(vm), relays: world.relays, mailboxes: world.mailboxes, frozen: [] },
      ...(vm === "p1" && world.n1 ? [{ id: "n1", name: "N1", hosts: [host("p1", vm), host("p3", vm)], relays: [], mailboxes: [], frozen: [] }] : []),
    ],
    self: { id: vm, hlcAheadMs: 0 },
    relaysHere: { url: `${urls.find((u) => !ctx.lab.off.has(u)) ?? urls[0]}/` },
  });
  ctx.relay = async (at, name) => (ctx.lab.off.delete(urls[{ a: 0, b: 1, elsewhere: 2 }[name]]), urls[{ a: 0, b: 1, elsewhere: 2 }[name]]);
  ctx.relayOff = async (at, name) => {
    for (const u of name ? [urls[{ a: 0, b: 1, elsewhere: 2 }[name]]] : urls) ctx.lab.off.add(u);
  };
  ctx.doctor = async () => JSON.stringify({ results: urls.slice(0, 2).map((u) => ({ id: `network.relay.${u.slice(8)}`, title: `The relay ${u} answers`, ...(ctx.lab.off.has(u) ? { status: "warn", detail: `${u} doesn't answer` } : { status: "ok", detail: "listed by lab; 2 ms away; a certificate from a CA you added (relay-ca.pem)" }) })) });
  ctx.udpCut = async (a, b, on) => {
    world.did.push(`udp ${on ? "cut" : "back"} ${a} ${b}`);
    ctx.lab.nft[a] = ctx.lab.nft[b] = on ? "cut" : null;
  };
  ctx.provide = {
    relays: async (id, list, add) => {
      world.did.push(`relays ${add ? "add" : "remove"} on ${id}`);
      world.relays = add ? [...world.relays, ...list] : world.relays.filter((u) => !list.includes(u));
    },
    mailbox: async (id, host, add) => {
      world.did.push(`mailbox ${add ? "add" : "remove"} ${host} on ${id}`);
      world.mailboxes = add ? [host] : [];
    },
    networks: async () => ((world.n1 = true), true),
    dropNetworks: async () => (world.n1 = false),
  };
  return { ctx, world };
}

test("the relay, mailbox and networks checks run across the peers: the lab adds what they need through the routes and takes it out again", async () => {
  for (const id of ["relay", "relay-sealed", "relay-unlisted", "relay-down", "mailbox", "networks"]) {
    const { ctx, world } = fakePeers();
    const r = await runCheck(CHECKS.find((c) => c.id === id), ctx);
    assert.equal(r.status, "ok", `${id}: ${r.detail}`);
    assert.deepEqual([world.relays, world.mailboxes, world.n1], [[], [], false], `${id} leaves the network as it found it`);
    assert.deepEqual(Object.values(ctx.lab.nft).filter(Boolean), [], `${id} puts UDP back`);
    if (id.startsWith("relay")) {
      assert.equal(ctx.lab.off.size, 3, `${id} stops the relays it started`);
      assert.equal(world.did[0], "relays add on p1", `${id}: p1 lists the relays`);
      assert.ok(world.did.includes("udp cut p1 p2"), `${id} cuts UDP between the pair, not a VM's firewall`);
      if (id === "relay") assert.match(r.detail, /p2/, "relay says p2");
    }
    if (id === "mailbox") assert.deepEqual(world.did, ["mailbox add p3 on p1", "mailbox remove p3 on p1"], "p3 is named a mailbox, then taken off");
  }
  // Without a third peer there is nobody to name or to share with.
  const { ctx } = fakePeers();
  delete ctx.third;
  assert.deepEqual(await runCheck(CHECKS.find((c) => c.id === "mailbox"), ctx), { status: "owner", detail: OWNER.mailbox });
  // The relays' relay-sealed capture is on the cell, where they run.
  const seen = [];
  const sealed = fakePeers().ctx;
  sealed.capture = async (at, verb) => (seen.push(at), verb === "start" ? true : { bytes: 4096, found: false });
  assert.equal((await runCheck(CHECKS.find((c) => c.id === "relay-sealed"), sealed)).status, "ok");
  assert.deepEqual([...new Set(seen)], ["cell"]);
});

test("the bridge's UDP rules drop UDP between two peers, both ways, in a table of their own", () => {
  const r = bridgeUdpRules({ a: "06:aa:00:00:00:01", b: "06:AA:00:00:00:02" });
  assert.match(r, /^table bridge xenonet_lab_peers_udp\ndelete table bridge xenonet_lab_peers_udp\n/);
  assert.match(r, /ether saddr 06:aa:00:00:00:01 ether daddr 06:AA:00:00:00:02 meta l4proto udp drop/);
  assert.match(r, /ether saddr 06:AA:00:00:00:02 ether daddr 06:aa:00:00:00:01 meta l4proto udp drop/);
  assert.ok(!/xenonet_lab_peers\b(?!_udp)/.test(r), "the gap's table is left alone");
  assert.throws(() => bridgeUdpRules({ a: "x", b: "06:aa:00:00:00:02" }), /not a MAC address/);
  assert.match(BRIDGE_UDP_HEAL, /nft delete table bridge xenonet_lab_peers_udp/);
});

test("the bridge's rules cut one peer by MAC address, keep ARP, and let named peers through", () => {
  const cut = bridgeRules({ mac: "06:64:AB:41:B1:9C" });
  assert.match(cut, /^table bridge xenonet_lab_peers\ndelete table bridge xenonet_lab_peers\n/);
  assert.match(cut, /hook forward priority -10; policy accept;\n {4}ether type arp accept\n {4}meta pkttype \{ multicast, broadcast \} accept\n {4}ether saddr 06:64:AB:41:B1:9C drop\n {4}ether daddr 06:64:AB:41:B1:9C drop/);
  const one = bridgeRules({ mac: "06:64:ab:41:b1:9c", allow: ["06:aa:00:00:00:01", "06:aa:00:00:00:02"] });
  assert.match(one, /ether saddr 06:64:ab:41:b1:9c ether daddr != \{ 06:aa:00:00:00:01, 06:aa:00:00:00:02 \} drop/);
  assert.match(one, /ether daddr 06:64:ab:41:b1:9c ether saddr != \{ 06:aa:00:00:00:01, 06:aa:00:00:00:02 \} drop/);
  assert.throws(() => bridgeRules({ mac: "06:64:ab:41:b1:9c; drop" }), /not a MAC/);
  assert.throws(() => bridgeRules({ mac: "06:64:ab:41:b1:9c", allow: ["x"] }), /not a MAC/);
  assert.match(BRIDGE_HEAL, /nft delete table bridge xenonet_lab_peers/);
});

test("mdns, where this build doesn't say an address was found by mDNS, is shown by two peers finding each other with only each other in reach", async () => {
  const host = (h, mdns) => ({ id: h, online: true, found: mdns ? ["mdns"] : ["record"], path: "direct" });
  const lab = { steps: [], restarted: false };
  const ctx = { ...fakeLab(), pair: ["p1", "p2"], joinHint: OWNER.peersJoin };
  ctx.state = async () => ({ networks: [{ id: "n", name: "peers", hosts: [host("p1"), host("p2")], frozen: [] }] });
  ctx.cut = async (vm, allow) => lab.steps.push(`cut ${vm} ${allow ? allow.join("+") : "off"}`);
  ctx.service = async (vm, verb) => lab.steps.push(`${verb} ${vm}`);
  const r = await runCheck(CHECKS.find((c) => c.id === "mdns"), ctx);
  assert.equal(r.status, "ok");
  assert.match(r.detail, /after both started again with only p1 and p2 in reach/);
  assert.deepEqual(lab.steps, ["cut p2 p1", "stop p1", "stop p2", "start p1", "start p2", "cut p2 off"], "the cut is lifted at the end");
  // If they don't find each other, it fails and still lifts the cut.
  let after = false;
  const stuck = { ...ctx, steps: [] };
  stuck.service = async (vm, verb) => {
    after ||= verb === "start";
  };
  stuck.state = async () => ({ networks: [{ id: "n", hosts: [after ? { id: "p1", online: false, path: null } : host("p1"), after ? { id: "p2", online: false, path: null } : host("p2")] }] });
  stuck.cut = async (vm, allow) => lab.steps.push(`stuck cut ${allow ? "on" : "off"}`);
  const f = await runCheck(CHECKS.find((c) => c.id === "mdns"), stuck);
  assert.equal(f.status, "FAIL");
  assert.equal(lab.steps.at(-1), "stuck cut off");
});

test("a message to a session on another machine goes to the agent id that machine lists it by", async () => {
  const sent = [];
  const ctx = { ...fakeLab(), pair: ["p1", "p2"], joinHint: OWNER.peersJoin };
  const base = ctx.standin;
  ctx.state = async () => ({ networks: [{ id: "n", hosts: [{ id: "p1", online: true, path: "direct" }, { id: "p2", online: true, path: "direct" }] }] });
  ctx.standin = async (vm, o) => {
    if (o.calls?.some((c) => c.name === "peers")) return [{ name: "peers", at: 1, done: 2, found: true, text: JSON.stringify([{ id: "agt_remote", host: "p2" }]) }];
    for (const c of o.calls ?? []) if (c.name === "send") sent.push(c.arguments.to);
    return base(vm, o);
  };
  ctx.standinLater = (vm, o) => ({ ready: Promise.resolve(), done: Promise.resolve([{ name: "inbox", at: 1, done: 3, text: [...sent].length ? "x" : "" }]) });
  await runCheck(CHECKS.find((c) => c.id === "lan-message"), ctx);
  assert.deepEqual(sent, ["agt_remote"], "not the session's own id, which the other machine never lists");
});
