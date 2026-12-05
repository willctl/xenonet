#!/usr/bin/env node
// The XenoNet lab: Linux machines on this Mac, each an Adytum Lima cell, to
// test XenoNet against several machines. scripts/lab/README.md says how to
// use it. Commands take the lab's cells by host id (vm1, vm2), or all of
// them when none is named.
//
//   npm run lab -- status
//   npm run lab -- build [ubuntu] [--ref <git ref>]
//   npm run lab -- clone vm1|vm2
//   npm run lab -- up [vm…]
//   npm run lab -- down [vm…]
//   npm run lab -- push [vm…] [--ref <git ref>]
//   npm run lab -- check [vm…] [--only <check,…>]
//   npm run lab -- teardown [--yes]
//   npm run lab -- peers up|form|check|status|down|rm   (many peers in one cell)
//
// It never signs in to anything and never reads a sign-in: the owner signs
// in inside each cell (README.md, "Signing in"). It never joins a machine
// to a network either: that's the owner's too (README.md, "The transport
// checks").
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { randomBytes, randomUUID } from "node:crypto";
import { spawn, spawnSync } from "node:child_process";
import { fileURLToPath } from "node:url";
import { BASES, VMS, LAB_CELLS, PEERS, PEER_CELLS, PEER_RUNTIME, WALL, NETWORK, SIZE, DEMO_PORT, REAL_PORT, LAN_DEV, LAB_USER, adytumPin, isPeer, labPaths, envFileText, guestScript, peerCell, peerIds, shq } from "./config.mjs";
import { reposScript } from "./fixtures.mjs";
import { BRIDGE_HEAL, BRIDGE_UDP_HEAL, CHECKS, HEAL, PEER_CHECKS, PEER_OWNER, OWNER, UDP_PORT, addrsOf, bridgeRules, bridgeUdpRules, hostOf, networksOf, nonce, online, rules, runCheck } from "./transport.mjs";
import { XCHECKS, runXCheck, xenolithOps } from "./xenolith.mjs";
import { cargoCommand } from "../cargo.mjs";

const HERE = path.dirname(fileURLToPath(import.meta.url));
const REPO = path.resolve(HERE, "../..");
const VERSIONS = JSON.parse(fs.readFileSync(path.join(HERE, "versions.json"), "utf8"));
const GUEST = fs.readFileSync(path.join(HERE, "guest.sh"), "utf8");
const XGUEST = fs.readFileSync(path.join(HERE, "xenolith.sh"), "utf8");
const paths = labPaths();
const home = os.homedir();

class LabError extends Error {}
const fail = (message) => {
  throw new LabError(message);
};
const say = (message) => console.log(`  ${message}`);
const step = (message) => console.log(`\n${message}`);

// ---------- running things ----------

function run(cmd, args, { input, capture = false, env, cwd, allowFail = false, timeout } = {}) {
  const r = spawnSync(cmd, args, {
    input,
    cwd,
    env: env ?? process.env,
    encoding: Buffer.isBuffer(input) ? undefined : "utf8",
    timeout,
    maxBuffer: 256 * 1024 * 1024,
    stdio: [input == null ? "ignore" : "pipe", capture ? "pipe" : "inherit", capture ? "pipe" : "inherit"],
  });
  if (Buffer.isBuffer(r.stdout)) r.stdout = r.stdout.toString("utf8");
  if (Buffer.isBuffer(r.stderr)) r.stderr = r.stderr.toString("utf8");
  if (r.error && r.error.code !== "ETIMEDOUT") fail(`${cmd}: ${r.error.message}`);
  if (r.status !== 0 && !allowFail) {
    const why = (r.stderr ?? "").trim().split("\n").pop();
    fail(`${path.basename(cmd)} ${args.find((a) => !a.startsWith("-")) ?? ""} failed${why ? `: ${why}` : ""}`);
  }
  return r;
}

// ---------- Adytum ----------

// Adytum's command at the rev XenoNet pins, built once into ~/.xenonet-lab
// with the toolchain this checkout pins.
function ensureAdytum() {
  const rev = adytumPin(fs.readFileSync(path.join(REPO, "Cargo.toml"), "utf8"));
  if (!paths.ownAdytum) {
    if (!fs.existsSync(paths.adytum)) fail(`XENONET_LAB_ADYTUM names ${paths.adytum}, which isn't there`);
    return;
  }
  let have = "";
  try {
    have = fs.readFileSync(paths.adytumRev, "utf8").trim();
  } catch {}
  if (have === rev && fs.existsSync(paths.adytum)) return;
  step(`Building Adytum ${rev.slice(0, 7)}, the rev XenoNet pins, into ${paths.root.replace(home, "~")}`);
  const [file, argv, env] = cargoCommand(["install", "--quiet", "--locked", "--force", "--git", "https://github.com/willctl/adytum", "--rev", rev, "--root", paths.root, "adytum-cli"]);
  run(file, argv, { env, cwd: REPO });
  fs.writeFileSync(paths.adytumRev, `${rev}\n`);
}

// `adytum exec` ends stderr with a line of its own when the command fails
// ("adytum: the command exited with status N."), which would hide the
// command's last line, the one the checks report.
const EXEC_STATUS = /^adytum: the command exited with status \d+\.\n?$/m;
// A container's `exec` adds a line of nerdctl's own when the command fails.
const NERDCTL_NOISE = /^time="[^"]*" level=fatal msg="exec failed with exit code \d+"\n?$/m;
function adytum(args, opts) {
  const r = run(paths.adytum, args, opts);
  if (args[0] === "exec" && typeof r.stderr === "string") r.stderr = r.stderr.replace(EXEC_STATUS, "").replace(NERDCTL_NOISE, "");
  return r;
}

// The lab's cells, as `adytum ls` lists them, by name.
function cells() {
  const r = adytum(["ls", "--json"], { capture: true, allowFail: true });
  let listed = [];
  try {
    listed = JSON.parse(r.stdout).cells ?? [];
  } catch {}
  const out = {};
  const walk = (list) => {
    for (const c of list) {
      if (LAB_CELLS.includes(c.name) || PEER_CELLS.includes(c.name)) out[c.name] = c;
      walk(c.children ?? []);
    }
  };
  walk(listed);
  return out;
}
const isRunning = (c) => /running/i.test(c?.state ?? "");

function checkLima() {
  const v = run("limactl", ["--version"], { capture: true }).stdout.match(/(\d+)\.(\d+)\.(\d+)/);
  if (!v || Number(v[1]) < 2 || (Number(v[1]) === 2 && Number(v[2]) < 1)) fail("the lab needs Lima 2.1 or later (brew install lima)");
}

// A command in a cell as the lab user, and a script as root. `adytum exec`
// passes stdin through when it isn't a terminal and exits with the
// command's code.
const inCell = (cell, argv, opts = {}) => adytum(["exec", cell, "--", ...argv], opts);
const vmSh = (cell, cmd, input) => inCell(cell, ["bash", "-c", cmd], { capture: true, allowFail: true, input });
const asRoot = (cell, script) => adytum(["exec", "--root", cell, "--", "bash", "-c", script], { capture: true, allowFail: true });

// One of guest.sh's steps, as the lab user, or as root.
const guestVars = (vars) => ({ LAN_DEV, LAB_USER, ...vars });
const guest = (cell, name, vars = {}, opts = {}) => inCell(cell, ["bash", "-s"], { ...opts, input: guestScript(name, guestVars(vars), GUEST) });
const rootStep = (cell, name, vars = {}) => adytum(["exec", "--root", cell, "--", "bash", "-s"], { input: guestScript(name, guestVars(vars), GUEST) });

// A guest step left running while the lab does something else: `waitFor`
// resolves once its output matches, `done` when it exits.
function later(cell, name, vars = {}) {
  const child = spawn(paths.adytum, ["exec", cell, "--", "bash", "-s"], { stdio: ["pipe", "pipe", "ignore"] });
  child.stdin.end(guestScript(name, guestVars(vars), GUEST));
  let stdout = "";
  const seen = [];
  child.stdout.on("data", (d) => {
    stdout += d;
    for (const w of seen) if (w.re.test(stdout)) w.resolve();
  });
  const done = new Promise((resolve) => child.once("close", (status) => resolve({ status, stdout })));
  const waitFor = (re, ms = 30000) =>
    new Promise((resolve, reject) => {
      if (re.test(stdout)) return resolve();
      const timer = setTimeout(() => reject(new LabError(`${name} in ${cell} didn't get ready`)), ms);
      seen.push({ re, resolve: () => (clearTimeout(timer), resolve()) });
      done.then(() => (clearTimeout(timer), re.test(stdout) ? resolve() : reject(new LabError(`${name} in ${cell} ended before it was ready`))));
    });
  return { waitFor, done };
}

// XenoNet's code reaches a cell as a git bundle on adytum exec's stdin, so
// a cell needs no GitHub access: only the commits it lacks, when it has the
// branch's last ones. Another branch (Xenolith 1.x's, for the rehearsal) is
// only a ref there.
function pushXenoNet(cell, ref, branch = "lab") {
  const git = (args, opts = {}) => run("git", args, { cwd: REPO, capture: true, ...opts });
  const sha = git(["rev-parse", "--verify", `${ref}^{commit}`]).stdout.trim();
  const have = guest(cell, "have", { BRANCH: branch }, { capture: true, allowFail: true }).stdout?.trim() ?? "";
  if (have === sha) return say(`${ref} (${sha.slice(0, 7)}) is there already`);
  const known = /^[0-9a-f]{40}$/.test(have) && git(["merge-base", "--is-ancestor", have, sha], { allowFail: true }).status === 0;
  const bundle = path.join(fs.mkdtempSync(path.join(os.tmpdir(), "xenonet-lab-")), "push.bundle");
  try {
    const tip = `refs/xenonet-lab/push`;
    git(["update-ref", tip, sha]);
    git(["bundle", "create", "--quiet", bundle, known ? `${have}..${tip}` : tip]);
    git(["update-ref", "-d", tip]);
    const into = `/home/${LAB_USER}/.cache/xenonet-lab-push.bundle`;
    inCell(cell, ["sh", "-c", `mkdir -p "$HOME/.cache" && cat > ${into}`], { input: fs.readFileSync(bundle) });
    guest(cell, "receive", { BUNDLE: into, SHA: sha, BRANCH: branch });
  } finally {
    fs.rmSync(path.dirname(bundle), { recursive: true, force: true });
  }
  say(`sent ${ref} (${sha.slice(0, 7)})${known ? ", what was new since the last push" : ""}`);
}

// ---------- which cells ----------

// The cells named, which have to exist, or every one that does.
function pick(ids) {
  for (const id of ids) if (!VMS[id]) fail(`"${id}" isn't one of the lab's machines (${Object.keys(VMS).join(", ")})`);
  const all = cells();
  for (const id of ids) if (!all[VMS[id].cell]) fail(`${id} isn't cloned yet: npm run lab -- clone ${id}`);
  return ids.length ? ids : Object.keys(VMS).filter((id) => all[VMS[id].cell]);
}

function running(id) {
  if (!isRunning(cells()[VMS[id].cell])) fail(`${id} isn't running: npm run lab -- up ${id}`);
  return VMS[id].cell;
}

function facts(cell) {
  const r = guest(cell, "facts", {}, { capture: true, allowFail: true });
  return Object.fromEntries((r.stdout ?? "").split("\n").filter((l) => l.includes("=")).map((l) => [l.slice(0, l.indexOf("=")), l.slice(l.indexOf("=") + 1)]));
}

function report(id) {
  const f = facts(VMS[id].cell);
  const ok = (h) => (/"ok":true/.test(h ?? "") ? "answers" : "doesn't answer");
  say(`XenoNet ${f.commit ?? "?"}`);
  say(`127.0.0.1:${REAL_PORT} (xenonet.service, ${f.xenonet || "?"}): ${ok(f["health-47840"])}`);
  say(`127.0.0.1:${DEMO_PORT} (xenonet-demo.service, ${f["xenonet-demo"] || "?"}): ${ok(f["health-47841"])}`);
  say(`${f.versions ?? ""}; time zone ${f.zone ?? "?"}`);
  say(`on the lab's LAN (${NETWORK}, ${LAN_DEV}): ${f.lan || "no address"}`);
}

// ---------- commands ----------

function status() {
  ensureAdytum();
  const all = cells();
  const row = (name, role) => console.log(`  ${name.padEnd(24)} ${(all[name]?.state ?? "not built").padEnd(10)} ${role}`);
  console.log(`The XenoNet lab (Adytum cells behind ${WALL}, on ${NETWORK})`);
  for (const b of Object.values(BASES)) row(b.cell, `golden copy, ${b.os}`);
  for (const [id, vm] of Object.entries(VMS)) row(vm.cell, `${id}: ${BASES[vm.base].os}, ${vm.timezone}`);
  for (const [id, vm] of Object.entries(VMS)) {
    if (!isRunning(all[vm.cell])) continue;
    step(id);
    report(id);
  }
  step("On this Mac");
  const df = run("df", ["-k", home], { capture: true, allowFail: true }).stdout?.trim().split("\n").pop()?.split(/\s+/);
  if (df?.[3]) say(`free disk: ${(Number(df[3]) / 1024 / 1024).toFixed(1)} GiB`);
}

// A golden copy that stopped halfway (a download failed, say) picks up
// where it was: every step can run again.
function build([which = "ubuntu"], flags) {
  const b = BASES[which] ?? fail(`build takes ${Object.keys(BASES).join(" or ")}`);
  checkLima();
  ensureAdytum();
  const existing = cells()[b.cell];
  const ref = flags.ref ?? "HEAD";
  if (!existing) {
    step(`Creating ${b.cell}: ${b.os}, ${SIZE.cpus} CPUs, ${SIZE.memoryMib} MiB, ${SIZE.diskGib} GiB, behind ${WALL} on ${NETWORK}`);
    adytum(["create", b.cell, "--image", b.image, "--wall", WALL, "--network", NETWORK, "--cpus", String(SIZE.cpus), "--memory", String(SIZE.memoryMib), "--disk", String(SIZE.diskGib)]);
  }
  if (!isRunning(existing)) {
    step(existing ? "Starting it again." : "Starting it.");
    adytum(["start", b.cell]);
  }
  step("As root: git, the build's compiler, openssl, tcpdump, and linger for the lab user");
  rootStep(b.cell, "rootsetup");
  rootStep(b.cell, "zone", { ZONE: "UTC" });
  step(`Installing Node ${VERSIONS.node.version}, Codex ${VERSIONS.codex} and Claude Code ${VERSIONS.claude}`);
  guest(b.cell, "tools", { NODE_VERSION: VERSIONS.node.version, NODE_SHA256: VERSIONS.node.sha256["linux-arm64"], CLAUDE_VERSION: VERSIONS.claude, CODEX_VERSION: VERSIONS.codex });
  step("XenoNet");
  pushXenoNet(b.cell, ref);
  guest(b.cell, "deploy");
  guest(b.cell, "smoke");
  guest(b.cell, "seal");
  rootStep(b.cell, "rootseal");
  step("Stopping it. It's never signed in to; working cells are clones of it.");
  adytum(["stop", b.cell]);
}

function clone([id]) {
  const vm = VMS[id] ?? fail(`clone takes ${Object.keys(VMS).join(" or ")}`);
  const b = BASES[vm.base];
  ensureAdytum();
  const all = cells();
  if (!all[b.cell]) fail(`build its golden copy first: npm run lab -- build ${vm.base}`);
  if (isRunning(all[b.cell])) fail(`${b.cell} is running; stop it first (adytum stop ${b.cell})`);
  if (all[vm.cell]) fail(`${vm.cell} already exists`);
  step(`Cloning ${vm.cell} from ${b.cell}`);
  adytum(["clone", b.cell, vm.cell]);
  step("Starting it.");
  adytum(["start", vm.cell]);
  rootStep(vm.cell, "zone", { ZONE: vm.timezone });
  step(`${id}: made-up repos`);
  inCell(vm.cell, ["bash", "-s"], { input: reposScript(id) });
  step(`${id}: its settings and its two XenoNets`);
  guest(vm.cell, "vm", { XENONET_ENV: envFileText(vm.env) });
  report(id);
}

function up(ids) {
  ensureAdytum();
  const all = cells();
  for (const id of pick(ids)) {
    step(id);
    if (!isRunning(all[VMS[id].cell])) adytum(["start", VMS[id].cell]);
    guest(VMS[id].cell, "answering");
    report(id);
  }
}

function down(ids) {
  ensureAdytum();
  const all = cells();
  for (const id of pick(ids)) {
    if (isRunning(all[VMS[id].cell])) adytum(["stop", VMS[id].cell]);
    say(`${id}: stopped`);
  }
}

function push(ids, flags) {
  ensureAdytum();
  const ref = flags.ref ?? "HEAD";
  for (const id of pick(ids)) {
    const cell = running(id);
    step(`${id}: XenoNet ${ref}`);
    pushXenoNet(cell, ref);
    guest(cell, "deploy");
    report(id);
  }
}

// A server on the Mac's 127.0.0.1, in a process of its own, for a guest to
// fail to reach.
function canary() {
  return new Promise((resolve, reject) => {
    const child = spawn(process.execPath, ["-e", `require("http").createServer((q, s) => s.end("xenonet-lab-canary")).listen(0, "127.0.0.1", function () { console.log(this.address().port); })`], { stdio: ["ignore", "pipe", "inherit"] });
    child.stdout.once("data", (d) => resolve({ port: Number(String(d).trim()), stop: () => child.kill() }));
    child.once("error", reject);
  });
}

// The Mac's own names, as whole words, to look for in what a guest holds.
// They're read here, searched for here, and never printed or sent to a
// guest.
function macNames() {
  const names = [os.userInfo().username];
  const full = run("id", ["-F"], { capture: true, allowFail: true }).stdout?.trim();
  if (full) names.push(full, ...full.split(/\s+/).filter((w) => w.length > 2));
  return [...new Set(names)].filter(Boolean).map((n) => new RegExp(`(^|[^\\p{L}\\p{N}])${n.replace(/[.*+?^${}()|[\]\\]/g, "\\$&")}($|[^\\p{L}\\p{N}])`, "iu"));
}

// Each cell's own checks: its XenoNets, the loopback block, mounts, names
// and root.
function vmChecks(id, cell, target, mine, record) {
  const sh = (cmd, input) => vmSh(cell, cmd, input);
  const f = facts(cell);
  record(/"ok":true/.test(f["health-47840"] ?? ""), `XenoNet answers on 127.0.0.1:${REAL_PORT}`);
  record(/"ok":true/.test(f["health-47841"] ?? ""), `the demo XenoNet answers on 127.0.0.1:${DEMO_PORT}`);
  const local = run("curl", ["-s", "-m", "3", `http://127.0.0.1:${target.port}/`], { capture: true, allowFail: true }).stdout;
  // Every address a guest could take for the Mac: Lima's name for it, each
  // default gateway and Lima's user-mode host address.
  const lines = (name) => (guest(cell, name, {}, { capture: true, allowFail: true }).stdout ?? "").split("\n").filter(Boolean);
  const host = lines("hostaddr");
  const gateways = lines("macgateways");
  const reached = gateways.filter((a) => sh(`curl -s -m 3 http://${a}:${target.port}/`).stdout.includes("xenonet-lab-canary"));
  const detail = local !== "xenonet-lab-canary" ? "the canary server on this Mac doesn't answer here" : reached.length ? `from ${id}, ${reached.join(", ")} reached the server on this Mac's 127.0.0.1` : host.length ? `a server there answers here, and ${id} tried ${gateways.length} addresses` : `host.lima.internal doesn't resolve in ${id}`;
  record(local === "xenonet-lab-canary" && host.length > 0 && reached.length === 0, `can't reach this Mac's 127.0.0.1 through ${gateways.join(", ") || "any gateway"}, host.lima.internal (${host.join(", ") || "not resolved"}) included`, detail);
  const net = sh("curl -s -o /dev/null -m 10 -w '%{http_code}' https://api.anthropic.com").stdout.trim();
  record(/^[1-5]\d\d$/.test(net), "reaches the internet", `api.anthropic.com: HTTP ${net}`);
  record(Boolean(f.lan), `has an address on the lab's LAN (${NETWORK}, ${LAN_DEV})`, f.lan || "none");
  const listening = sh("ss -ltnH").stdout.split("\n").map((l) => l.trim().split(/\s+/)[3]).filter((a) => /:(47840|47841)$/.test(a ?? ""));
  record(listening.length >= 2 && listening.every((a) => a.startsWith("127.0.0.1:")), "XenoNet's API listens on 127.0.0.1 only", listening.join(", "));
  // What Lima or a share would mount: virtiofs, 9p, sshfs (fuse.sshfs),
  // NFS or SMB. fusectl, the kernel's own, isn't one.
  const mounts = sh("findmnt -rn -o FSTYPE,TARGET").stdout.split("\n").filter((l) => /^(virtiofs|9p|fuse\.\S+|nfs4?|cifs|smb3) /.test(l));
  record(mounts.length === 0, "nothing is mounted from this Mac", mounts.join(", "));
  const held = sh("cat /etc/passwd /etc/group ~/.gitconfig; hostname; git config --global user.name").stdout;
  const gitName = held.trim().split("\n").pop();
  record(gitName === "Nova" && !mine.some((n) => n.test(held)), "only made-up names", `the lab user is ${LAB_USER}, git's is "${gitName}"`);
  const nosudo = sh("sudo -n true 2>&1; echo exit=$?").stdout;
  const root = asRoot(cell, "id -u").stdout?.trim();
  record(!/exit=0/.test(nosudo) && root === "0", `${LAB_USER} has no sudo; root comes only through adytum exec --root from this Mac`);
}

// What the transport checks (transport.mjs) do in the cells: in the VMs
// (vm1, vm2) or, with `pair` naming two peers, in the peers' containers.
// A machine is told by its id: p1, p2… are containers in the peers' cell,
// and the rest are VMs.
// The peers' relays and the cell that holds them are named "cell" here: the
// relays run in the cell, which the peers reach at its address on their bridge.
const PEER_RELAY_HOST = "cell";

const sleepSync = (ms) => Atomics.wait(new Int32Array(new SharedArrayBuffer(4)), 0, 0, ms);

function transportCtx(both, pair, third) {
  const cellOf = (id) => (id === PEER_RELAY_HOST ? PEERS.cell : isPeer(id) ? peerCell(id) : VMS[id].cell);
  const json = (s) => {
    try {
      return JSON.parse(s);
    } catch {
      return null;
    }
  };
  const lines = (s) => String(s ?? "").split("\n").map(json).filter(Boolean);
  // A peer's XenoNet keeps its credential under its run's state folder.
  const env = (id) => (isPeer(id) ? { XENONET_RUNTIME_DIR: PEER_RUNTIME } : {});
  const g = (id, name, vars = {}, opts = {}) => guest(cellOf(id), name, { ...env(id), ...(isPeer(id) ? { HOURS: String(PEERS.hours), ...(process.env.LAB_RUST_LOG ? { RUST_LOG: process.env.LAB_RUST_LOG } : {}) } : {}), ...vars }, { capture: true, allowFail: true, ...opts });
  const vars = ({ session, project, calls = [], register = true, end = false }) => ({ SESSION: session, PROJECT: project, CALLS: JSON.stringify(calls), REGISTER: register ? "1" : "0", END: end ? "1" : "0" });
  const lan = (id) => addrsOf(g(id, "lanaddrs").stdout ?? "");
  const answering = (id) => g(id, "answering", {}, { timeout: 90000 });
  const xenonet = (id) => (isPeer(id) ? `PATH="$HOME/bin:$PATH" XENONET_RUNTIME_DIR=${PEER_RUNTIME} xenonet` : "~/.local/bin/xenonet");
  // The peer's MAC address on its network, which the bridge's rules name.
  const macOf = (id) => {
    const mac = (g(id, "peerfacts").stdout ?? "").match(/^mac=([0-9a-f:]{17})$/m)?.[1];
    if (!mac) fail(`${id}: no MAC address on ${LAN_DEV}`);
    return mac;
  };
  const nftAs = (cell, text) => asRoot(cell, text ? `printf %s ${shq(Buffer.from(text).toString("base64"))} | base64 -d | nft -f -` : HEAL);
  const subjects = {};
  // The peers' bridge in the cell: its address, which the peers reach the
  // cell at (the relays' TLS names it), and its interface, for a capture.
  let bridge = null;
  const bridgeOf = () => {
    if (bridge) return bridge;
    const ip = (g(pair[0], "peerfacts").stdout ?? "").match(/^ip=(\d+\.\d+\.\d+)\.\d+$/m)?.[1];
    if (!ip) fail(`${pair[0]}: no address on ${LAN_DEV}`);
    const addr = `${ip}.1`;
    const dev = asRoot(PEERS.cell, `ip -o -4 addr show | awk -v a=${addr} '$4 ~ "^" a "/" {print $2}'`).stdout?.trim();
    if (!dev) fail(`${PEERS.cell}: no interface holds ${addr}`);
    return (bridge = { addr, dev });
  };
  // `xenonet net …` inside a peer, which a throwaway service takes from its
  // credential as the window's; an HTTP request when the command won't ask.
  const cli = (id, args) => {
    const r = peerSh(id, `xenonet ${args}`);
    if (r.status !== 0) fail(`${id}: xenonet ${args.split(" ").slice(0, 3).join(" ")}: ${(r.stderr || r.stdout || "").trim().split("\n").pop()}`);
    return r.stdout ?? "";
  };
  const api = (id, method, apiPath, body = {}) => {
    const r = g(id, "peerapi", { METHOD: method, API_PATH: apiPath, BODY: JSON.stringify(body) });
    const status = Number((r.stdout ?? "").match(/^status=(\d+)$/m)?.[1] ?? 0);
    const text = (r.stdout ?? "").replace(/^status=\d+\n/, "");
    if (status !== 200) fail(`${id}: ${method} ${apiPath}: ${status} ${text.slice(0, 200)}`);
    return json(text);
  };
  // A peer's XenoNet stopping and starting, as `down` and `up` for a peer.
  const service = (id, verb) => {
    if (isPeer(id)) {
      const r = g(id, verb === "start" ? "peerstart" : "peerstop", { HOURS: String(PEERS.hours) });
      if (r.status !== 0) fail(`${id}: ${verb}: ${(r.stderr ?? "").trim().split("\n").pop()}`);
      return;
    }
    if (verb !== "start") return g(id, "stopreal");
    g(id, "startreal");
    answering(id);
  };
  let relayBuilt = false;
  return {
    both,
    pair,
    third,
    relayHost: pair ? PEER_RELAY_HOST : undefined,
    // What the owner would do for a check's network; the peers form their own.
    joinHint: pair ? OWNER.peersJoin : undefined,
    lanDev: LAN_DEV,
    hostAddr: (id) => String(g(id, "hostaddr").stdout ?? "").split("\n").filter(Boolean),
    sleep: (ms) => new Promise((r) => setTimeout(r, ms)),
    session: () => randomUUID(),
    // The commits a machine's XenoNet was built from (a peer's: its cell's),
    // or ("here") this checkout's.
    subjects: (id) =>
      (subjects[id] ??= String(
        (id === "here" ? run("git", ["log", "--format=%s", "-n", "5000"], { cwd: REPO, capture: true, allowFail: true }) : isPeer(id) ? guest(PEERS.cell, "subjects", {}, { capture: true, allowFail: true }) : g(id, "subjects")).stdout ?? "",
      )
        .split("\n")
        .filter(Boolean)),
    state: (id) => json(g(id, "netstate").stdout),
    standin: (id, o) => lines(g(id, "standin", vars(o), { timeout: 200000 }).stdout),
    standinLater: (id, o) => {
      const p = later(cellOf(id), "standin", { ...env(id), ...vars(o) });
      return { ready: p.waitFor(/"ready":true/), done: p.done.then((r) => lines(r.stdout)) };
    },
    lanAddrs: lan,
    nft: (id, text) => nftAs(cellOf(id), text),
    // `id` cut off its LAN but for the machines in `allow` (none, or null
    // to put it back). A VM: its own firewall, all but the user-v2
    // gateway (DNS); a peer: the bridge in its cell, which holds the rules.
    cut: async (id, allow) => {
      if (isPeer(id)) {
        if (!allow) return asRoot(PEERS.cell, BRIDGE_HEAL);
        const r = nftAs(PEERS.cell, bridgeRules({ mac: macOf(id), allow: allow.map(macOf) }));
        if (r.status !== 0) fail(`the bridge's rules didn't load: ${(r.stderr ?? "").trim().split("\n").pop()}`);
        return r;
      }
      if (!allow) return nftAs(cellOf(id), null);
      const gateway = String(g(id, "hostaddr").stdout ?? "").split("\n").filter(Boolean);
      const addrs = allow.flatMap(lan);
      return nftAs(cellOf(id), rules({ isolate: [LAN_DEV], allow: [...gateway, ...addrs] }));
    },
    // The Mac's clock plus the offset, with NTP off; null puts the Mac's
    // time back and NTP on.
    clock: (id, offset) => asRoot(cellOf(id), offset == null ? `date -s @${Math.round(Date.now() / 1000)} >/dev/null; timedatectl set-ntp true` : `timedatectl set-ntp false && date -s @${Math.round((Date.now() + offset) / 1000)} >/dev/null`),
    // A VM's cell stopped and started; a peer's XenoNet only (its container
    // stays, as the cell holds it).
    down: (id) => (isPeer(id) ? service(id, "stop") : adytum(["stop", cellOf(id)], { capture: true })),
    up: (id) => {
      if (isPeer(id)) return service(id, "start");
      if (!isRunning(cells()[cellOf(id)])) adytum(["start", cellOf(id)], { capture: true });
      answering(id);
    },
    service,
    // XenoNet's state dir, copied aside, put back from the copy, or the
    // copy dropped.
    snapshot: (id, what) => {
      const dir = isPeer(id) ? PEERS.stateDir : "$HOME/.local/state/xenonet";
      const cmd = { save: `rm -rf ${dir}.lab-copy && cp -a ${dir} ${dir}.lab-copy`, restore: `test -d ${dir}.lab-copy && rm -rf ${dir} && cp -a ${dir}.lab-copy ${dir}`, drop: `rm -rf ${dir}.lab-copy` }[what];
      if (vmSh(cellOf(id), cmd).status !== 0) fail(`${id}: couldn't ${what} XenoNet's state dir`);
    },
    // One of the lab's relays (guest.sh's relay step), started in a cell: its URL.
    relay: (id, name) => {
      const peers = id === PEER_RELAY_HOST;
      // The peers' cell builds iroh-relay once, in the build image, and the
      // relays' certificate names the cell's address on the peers' bridge.
      if (peers && !relayBuilt) {
        const b = adytum(["exec", "--root", PEERS.cell, "--", "bash", "-s"], { input: guestScript("peerrelaybuild", guestVars({ BUILD_IMAGE: PEERS.build, RELAY_VERSION: VERSIONS["iroh-relay"] }), GUEST), capture: true, allowFail: true, timeout: 30 * 60000 });
        if (b.status !== 0) fail(`iroh-relay didn't build in ${PEERS.cell}: ${(b.stderr ?? "").trim().split("\n").pop()}`);
        relayBuilt = true;
      }
      const where = peers ? { RELAY_IP: bridgeOf().addr, RELAY_BIN: `/home/${LAB_USER}/peers-bin/iroh-relay` } : {};
      const r = g(id, "relay", { RELAY_VERSION: VERSIONS["iroh-relay"], RELAY: name, ...where }, { timeout: 30 * 60000 });
      const url = (r.stdout ?? "").match(/^relay=(\S+)$/m)?.[1];
      if (!url) fail(`${id}: iroh-relay ${name} didn't start: ${(r.stderr ?? "").trim().split("\n").pop()}`);
      return url;
    },
    relayOff: (id, name) => g(id, "relayoff", { RELAY: name ?? "" }),
    relayMetrics: (id, name) => g(id, "relaymetrics", { RELAY: name }).stdout ?? "",
    // The lab's CA, from vm1 where the relays run, in each cell's
    // relay-ca.pem; a cell whose XenoNet started again for it answers before
    // this returns.
    trustCa: (ids) => {
      const at = pair ? PEER_RELAY_HOST : "vm1";
      const ca = (g(at, "relayca").stdout ?? "").match(/^ca=(\S+)$/m)?.[1];
      if (!ca) fail(`${at}: the lab's relay CA isn't there`);
      for (const id of ids) if (/^changed$/m.test(g(id, "trustca", { CA_PEM: ca, ...(isPeer(id) ? { PEER: "1" } : {}) }).stdout ?? "")) if (!isPeer(id)) answering(id);
    },
    ownRelay: (id, url, add) => g(id, "ownrelay", { URL: url, ADD: add ? "1" : "0" }),
    // A packet capture of the lab's LAN in a cell, as root: "start" says
    // whether it runs (false without tcpdump); "stop" ends it and says how
    // many bytes it caught and whether `text` was among them, then deletes it.
    capture: (id, verb, text = "") => {
      const file = "/tmp/xenonet-lab-check.pcap";
      // The peers' LAN is their bridge in the cell.
      const dev = id === PEER_RELAY_HOST ? bridgeOf().dev : LAN_DEV;
      // Its pid is kept: a pattern for pkill or pgrep -f would match the shell
      // that runs it.
      if (verb === "start") return asRoot(cellOf(id), `command -v tcpdump >/dev/null || exit 3; rm -f ${file}; setsid nohup tcpdump -i ${dev} -U -s 0 -w ${file} >/dev/null 2>&1 < /dev/null & echo $! > ${file}.pid; sleep 1; kill -0 $(cat ${file}.pid)`).status === 0;
      const out = asRoot(cellOf(id), `kill $(cat ${file}.pid) 2>/dev/null || true; rm -f ${file}.pid; sleep 1; echo "bytes=$(stat -c %s ${file} 2>/dev/null || echo 0)"; echo "found=$(grep -a -F -c -- ${shq(text || "-")} ${file} 2>/dev/null || echo 0)"; rm -f ${file}`).stdout ?? "";
      return { bytes: Number(out.match(/^bytes=(\d+)$/m)?.[1] ?? 0), found: text !== "" && Number(out.match(/^found=(\d+)$/m)?.[1] ?? 0) > 0 };
    },
    // UDP between two peers dropped on the cell's bridge, or let through.
    udpCut: pair
      ? async (a, b, on) => {
          if (!on) return asRoot(PEERS.cell, BRIDGE_UDP_HEAL);
          const r = nftAs(PEERS.cell, bridgeUdpRules({ a: macOf(a), b: macOf(b) }));
          if (r.status !== 0) fail(`the bridge's UDP rules didn't load: ${(r.stderr ?? "").trim().split("\n").pop()}`);
        }
      : undefined,
    // What the peers add themselves, through the throwaway mode's routes
    // (docs/design/test-identity.md, section 4), where a VM's owner does it
    // in the window.
    provide: pair
      ? {
          relays: async (id, urls, add) => {
            for (const url of urls) cli(id, `net relay ${add ? "add" : "remove"} ${shq(url)} --json`);
          },
          // The CLI won't ask to name a mailbox; the route takes the
          // credential as the window's.
          mailbox: async (id, host, add) => {
            api(id, "POST", "/api/net/mailboxes", { host, add });
          },
          // N1 of the first peer and the third. The first peer shares all into
          // N1 and no project into the peers' network (a project is shared by
          // its key, which a checkout the person confirmed gives; a made-up
          // session is in none), and takes it all back afterwards.
          networks: async (a) => {
            if (!third) fail("the networks check needs a third peer: npm run lab -- peers up 3");
            cli(a, "net set --mdns on --json");
            cli(a, `net create --name N1 --host ${a} --mdns on --json`);
            for (let attempt = 1, joined = false; !joined; attempt++) {
              const invite = json(cli(a, `net invite ${third} --network N1 --mdns on --json`));
              const r = peerSh(third, `xenonet net join ${shq(invite.invite)} ${shq(invite.code)} --mdns on --json`, { timeout: 180000 });
              joined = r.status === 0;
              if (!joined && attempt >= 8) fail(`${third} couldn't join N1: ${(r.stderr || r.stdout || "").trim().split("\n").pop()}`);
              if (!joined) sleepSync(4000);
            }
            cli(a, "net share all --network N1 --json");
            cli(third, "net share all --network N1 --json");
            cli(a, "net share none --network peers --json");
            return true;
          },
          dropNetworks: async (a) => {
            peerSh(third, "xenonet net leave --network N1 --force --json");
            peerSh(a, "xenonet net leave --network N1 --force --json");
            peerSh(a, "xenonet net share all --network peers --json");
          },
        }
      : undefined,
    doctor: (id) => vmSh(cellOf(id), `${xenonet(id)} doctor --json`).stdout ?? "",
    logs: (id) => vmSh(cellOf(id), `${xenonet(id)} logs --json`).stdout ?? "",
    // A datagram from one cell to another on the lab's LAN, or to a
    // multicast group there. Whether it came.
    udp: async (from, to, { group } = {}) => {
      const addr = lan(to).find((a) => !a.includes(":"));
      if (!addr) return false;
      const n = nonce("udp");
      const listener = later(cellOf(to), "udplisten", { PORT: String(UDP_PORT), GROUP: group ?? "", NONCE: n, DEV: LAN_DEV });
      await listener.waitFor(/^ready$/m, 15000);
      g(from, "udpsend", { ADDR: group ? "" : addr, GROUP: group ?? "", PORT: String(UDP_PORT), NONCE: n, DEV: LAN_DEV });
      return /^got$/m.test((await listener.done).stdout);
    },
  };
}

const WORDS = { ok: "ok  ", FAIL: "FAIL", wait: "wait", owner: "owner", skip: "skip" };

async function check(ids, flags) {
  ensureAdytum();
  const only = flags.only ? String(flags.only).split(",").filter(Boolean) : null;
  const names = [...CHECKS, ...XCHECKS].map((c) => c.id);
  for (const id of only ?? []) if (!names.includes(id)) fail(`no check "${id}": ${names.join(", ")}`);
  const tally = { ok: 0, FAIL: 0, wait: 0, owner: 0, skip: 0 };
  const line = (status, what, detail = "") => {
    tally[status]++;
    console.log(`  ${WORDS[status].padEnd(5)} ${what}${detail ? ` (${detail})` : ""}`);
  };
  const vms = pick(ids);
  if (!only) {
    const target = await canary();
    try {
      const mine = macNames();
      for (const id of vms) {
        const cell = running(id);
        step(id);
        vmChecks(id, cell, target, mine, (ok, what, detail) => line(ok ? "ok" : "FAIL", what, detail));
      }
    } finally {
      target.stop();
    }
  }
  const all = cells();
  const both = ["vm1", "vm2"].every((id) => vms.includes(id) && isRunning(all[VMS[id].cell]));
  step("Across the cells: the transport (phase 5's plan, 4b)");
  const ctx = transportCtx(both);
  if (both) for (const id of ["vm1", "vm2"]) ctx.nft(id, null);
  for (const c of CHECKS.filter((c) => !only || only.includes(c.id))) {
    const r = c.optIn && !only ? { status: "skip", detail: `only when named: ${c.optIn}` } : await runCheck(c, ctx);
    line(r.status, c.what, r.detail);
    if (r.status === "owner" && c.standIn) say(`      an agent looks at it in XenoNet Dev instead: ${c.standIn}`);
  }
  // Xenolith's (xenolith.mjs), each in the cells it needs.
  step("Across the cells: Xenolith (phase 6's plan, commit 27)");
  const has = (id) => Boolean(VMS[id]) && vms.includes(id) && isRunning(all[VMS[id].cell]);
  const hasRef = (ref) => run("git", ["rev-parse", "--verify", "--quiet", `${ref}^{commit}`], { cwd: REPO, capture: true, allowFail: true }).status === 0;
  const xguest = (id, name, vars = {}, opts = {}) => inCell(VMS[id].cell, ["bash", "-s"], { capture: true, allowFail: true, ...opts, input: guestScript(name, vars, XGUEST) });
  const pushRef = (id, ref, branch) => (hasRef(ref) ? (pushXenoNet(VMS[id].cell, ref, branch), true) : null);
  const xctx = Object.assign(ctx, { has, x: xenolithOps({ guest: xguest, push: pushRef, hasRef }) });
  for (const c of XCHECKS.filter((c) => !only || only.includes(c.id))) {
    const r = await runXCheck(c, xctx);
    line(r.status, c.what, r.detail);
    if (r.status === "owner" && c.standIn) say(`      an agent looks at it instead: ${c.standIn}`);
  }
  const parts = [`${tally.ok} ok`, tally.FAIL && `${tally.FAIL} failed`, tally.wait && `${tally.wait} not in this build yet`, tally.owner && `${tally.owner} need the owner`, tally.skip && `${tally.skip} skipped`].filter(Boolean);
  step(parts.join(", "));
  if (tally.FAIL) process.exitCode = 1;
}

// ---------- the peers ----------
//
// Many XenoNets in one cell's containers, formed into a network by the
// throwaway identity (docs/design/test-identity.md), so no person is needed
// and the transport checks that need only a network run against them
// (scripts/lab/README.md, "The peers").

// Seconds since the last lap, said.
function stopwatch() {
  let t = Date.now();
  return (what) => {
    const now = Date.now();
    say(`${what}: ${Math.round((now - t) / 1000)} s`);
    t = now;
  };
}

const freeGiB = () => Number(run("df", ["-k", home], { capture: true }).stdout.trim().split("\n").pop().split(/\s+/)[3]) / 1024 / 1024;

// A guest step in a peer's container (a failed one says what its last line was).
const peerStep = (id, name, vars = {}, opts = {}) => guest(peerCell(id), name, { XENONET_RUNTIME_DIR: PEER_RUNTIME, HOURS: String(PEERS.hours), ...vars }, { capture: true, allowFail: true, ...opts });
function mustStep(id, name, vars) {
  const r = peerStep(id, name, vars);
  if (r.status !== 0) fail(`${id}: ${name} failed: ${(r.stderr ?? "").trim().split("\n").pop()}`);
  return r;
}
// A command in a peer's container, with its XenoNet's command and credential.
const peerSh = (id, cmd, opts = {}) => inCell(peerCell(id), ["bash", "-c", `export PATH="$HOME/bin:$PATH" XENONET_RUNTIME_DIR=${PEER_RUNTIME}; ${cmd}`], { capture: true, allowFail: true, ...opts });

// The peers that exist and run, in order.
function livePeers() {
  const all = cells();
  return peerIds(PEERS.max).filter((id) => isRunning(all[peerCell(id)]));
}

function peersUp([count], flags) {
  const ids = peerIds(count === undefined ? PEERS.count : Number(count));
  checkLima();
  ensureAdytum();
  const free = freeGiB();
  if (free < 10) fail(`only ${free.toFixed(1)} GiB are free on this Mac; the peers need 10 at least`);
  const lap = stopwatch();
  const begun = Date.now();
  const existing = cells()[PEERS.cell];
  if (!existing) {
    step(`Creating ${PEERS.cell}: ${PEERS.size.cpus} CPUs, ${PEERS.size.memoryMib} MiB, ${PEERS.size.diskGib} GiB, containers on, behind ${WALL}`);
    adytum(["create", PEERS.cell, "--containers", "--wall", WALL, "--cpus", String(PEERS.size.cpus), "--memory", String(PEERS.size.memoryMib), "--disk", String(PEERS.size.diskGib)]);
    lap("created");
  }
  if (!isRunning(existing)) {
    step("Starting it.");
    adytum(["start", PEERS.cell]);
    lap("started");
  }
  step(`XenoNet ${flags.ref ?? "HEAD"} in ${PEERS.cell}, built in ${PEERS.build.split("@")[0].split("/").pop()}`);
  guest(PEERS.cell, "peerinit");
  pushXenoNet(PEERS.cell, flags.ref ?? "HEAD");
  lap("sent");
  adytum(["exec", "--root", PEERS.cell, "--", "bash", "-s"], { input: guestScript("peerbuild", guestVars({ BUILD_IMAGE: PEERS.build }), GUEST) });
  lap("built");
  const sha = guest(PEERS.cell, "peersha", {}, { capture: true }).stdout.trim();
  const out = fs.mkdtempSync(path.join(os.tmpdir(), "xenonet-lab-peers-"));
  try {
    for (const file of ["xenonet", "xenonet-throwaway", "built-from"]) adytum(["cp", `${PEERS.cell}:/home/${LAB_USER}/peers-bin/${file}`, path.join(out, file)]);
    lap("programs copied out");
    step(`${ids.length} peers on ${PEERS.network}: ${ids.join(", ")}`);
    for (const id of ids) {
      const name = peerCell(id);
      if (!cells()[name]) adytum(["create", name, "--kind", "container", "--image", PEERS.image, "--parent", PEERS.cell, "--runtime", PEERS.runtime, "--network", PEERS.network]);
      if (!isRunning(cells()[name])) adytum(["start", name]);
      const has = inCell(name, ["bash", "-c", "cat ~/bin/built-from 2>/dev/null"], { capture: true, allowFail: true }).stdout?.trim();
      if (has !== sha) {
        // A program that is running can't be written over.
        if (has) guest(name, "peerstop");
        inCell(name, ["mkdir", "-p", `${PEERS.home}/bin`]);
        for (const file of ["xenonet", "xenonet-throwaway", "built-from"]) adytum(["cp", path.join(out, file), `${name}:${PEERS.home}/bin/${file}`]);
      }
      // The made-up repos, which a fixture change reaches on a peer already built.
      inCell(name, ["bash", "-s"], { input: reposScript(id) });
      // XenoNet follows Claude Code's sessions only where `claude` is
      // installed, and the stand-in sessions are made up, so a stub that
      // answers --version stands in for it (nothing here runs a session).
      inCell(name, ["bash", "-c", `printf '#!/bin/sh\\necho "${VERSIONS.claude} (Claude Code)"\\n' > ${PEERS.home}/bin/claude && chmod 755 ${PEERS.home}/bin/claude`]);
      // A copy into a container doesn't keep the programs' execute bit.
      inCell(name, ["chmod", "755", `${PEERS.home}/bin/xenonet`, `${PEERS.home}/bin/xenonet-throwaway`]);
      lap(id);
    }
  } finally {
    fs.rmSync(out, { recursive: true, force: true });
  }
  // A run that was going when the cell stopped goes on, if its hour isn't up.
  for (const id of ids) {
    if (peerSh(id, "test -f ~/run-id").status !== 0) continue;
    const r = peerStep(id, "peerstart");
    say(`${id}: ${r.status === 0 ? "its run goes on" : `its run is over: ${(r.stderr ?? "").trim().split("\n").pop()}`}`);
  }
  say(`the cell and ${ids.length} peers: ${Math.round((Date.now() - begun) / 1000)} s`);
  say("npm run lab -- peers form");
}

// One peer's XenoNet as it sees the network: who's online, by which path,
// found how.
async function peersLook(ids) {
  const ctx = transportCtx(true, ids.slice(0, 2));
  const rows = [];
  for (const id of ids) {
    const st = await ctx.state(id);
    const net = networksOf(st)[0];
    for (const other of ids.filter((x) => x !== id)) {
      const h = hostOf(net, other);
      rows.push({ from: id, to: other, online: h?.online === true, path: h?.path ?? "none", found: [].concat(h?.found ?? []).join("+") || "nothing" });
    }
  }
  return rows;
}

async function peersForm(_args, flags) {
  checkLima();
  ensureAdytum();
  const ids = livePeers();
  if (ids.length < 2) fail("fewer than two peers run: npm run lab -- peers up");
  const lap = stopwatch();
  const runId = `lab-${randomBytes(4).toString("hex")}`;
  step(`A new run, ${runId}: each peer's state is made again, its XenoNet started as the throwaway program (${PEERS.hours} hour)`);
  for (const id of ids) {
    mustStep(id, "peernew", { RUN: runId });
    mustStep(id, "peerstart");
  }
  lap("started");
  const [first, ...rest] = ids;
  const ctx0 = { sleep: (ms) => new Promise((r) => setTimeout(r, ms)) };
  const cli = (id, args, opts) => peerSh(id, `xenonet ${args}`, opts);
  const must = (r, what) => {
    if (r.status !== 0) fail(`${what}: ${(r.stderr || r.stdout || "").trim().split("\n").pop()}`);
    return r.stdout;
  };
  must(cli(first, `net create --name peers --host ${first} --mdns on --json`), `${first} couldn't make the network`);
  say(`${first} made the network peers`);
  for (const id of rest) {
    // A founder takes joins a few seconds after it made the network (a join
    // right away is refused with "peer doesn't support any known protocol"),
    // so an invite that fails is made again.
    // The machine's own answer to mDNS is kept before its endpoint starts,
    // which a join does: so it's given first (a join's --mdns only dials).
    must(cli(id, "net set --mdns on --json"), `${id} couldn't turn mDNS on`);
    let joined = null;
    for (let attempt = 1; attempt <= 8 && joined?.status !== 0; attempt++) {
      const invite = JSON.parse(must(cli(first, `net invite ${id} --mdns on --json`), `${first} couldn't invite ${id}`));
      joined = cli(id, `net join ${shq(invite.invite)} ${shq(invite.code)} --mdns on --json`, { timeout: 180000 });
      if (joined.status !== 0) await ctx0.sleep(4000);
    }
    must(joined, `${id} couldn't join`);
    say(`${id} joined, with mDNS on`);
  }
  lap("formed");
  // Each peer sees the others online, by a direct path. (How an address was
  // found doesn't say "mdns" in this build: the mdns check shows mDNS.)
  const ctx = transportCtx(true, ids.slice(0, 2));
  let rows = [];
  const until = Date.now() + 90000;
  do {
    rows = await peersLook(ids);
    if (rows.every((r) => r.online && r.path === "direct")) break;
    await ctx.sleep(2000);
  } while (Date.now() < until);
  for (const r of rows) say(`${r.from} sees ${r.to}: ${r.online ? "online" : "OFFLINE"}, path ${r.path}, found by ${r.found}`);
  lap("each sees the others");
  const bad = rows.filter((r) => !(r.online && r.path === "direct"));
  const a = ids[0];
  const b = ids[1];
  const check = CHECKS.find((c) => c.id === "lan-message");
  const m = await runCheck(check, ctx);
  say(`a stand-in message ${a} to ${b}: ${m.status} (${m.detail})`);
  if (bad.length || m.status !== "ok") process.exitCode = 1;
}

async function peersCheck(_args, flags) {
  checkLima();
  ensureAdytum();
  const only = flags.only ? String(flags.only).split(",").filter(Boolean) : null;
  const known = [...PEER_CHECKS, ...Object.keys(PEER_OWNER)];
  for (const id of only ?? []) if (!known.includes(id)) fail(`no peers check "${id}": ${known.join(", ")}`);
  const ids = livePeers();
  const ctx = transportCtx(ids.length >= 2, ids.length >= 2 ? ids.slice(0, 2) : ["p1", "p2"], ids[2]);
  const tally = { ok: 0, FAIL: 0, wait: 0, owner: 0, skip: 0 };
  const line = (status, what, detail = "") => {
    tally[status]++;
    console.log(`  ${WORDS[status].padEnd(5)} ${what}${detail ? ` (${detail})` : ""}`);
  };
  step(`Across the peers ${ids.join(", ") || "(none running)"}: the transport checks that need only a network`);
  if (ctx.both) {
    await ctx.cut(ids[1], null);
    await ctx.udpCut(ids[0], ids[1], false);
  }
  for (const c of CHECKS.filter((c) => (!only || only.includes(c.id)) && (PEER_CHECKS.includes(c.id) || PEER_OWNER[c.id]))) {
    const what = c.what.replace(/\bvm1\b/g, ids[0] ?? "p1").replace(/\bvm2\b/g, ids[1] ?? "p2");
    if (PEER_OWNER[c.id]) {
      line("owner", what, `waits on ${PEER_OWNER[c.id]}`);
      continue;
    }
    const r = await runCheck(c, ctx);
    line(r.status, what, r.detail);
  }
  const parts = [`${tally.ok} ok`, tally.FAIL && `${tally.FAIL} failed`, tally.wait && `${tally.wait} not in this build yet`, tally.owner && `${tally.owner} stay the owner's`, tally.skip && `${tally.skip} skipped`].filter(Boolean);
  step(parts.join(", "));
  if (tally.FAIL) process.exitCode = 1;
}

function peersStatus() {
  ensureAdytum();
  const all = cells();
  const cell = all[PEERS.cell];
  console.log(`The peers (${PEERS.cell}, behind ${WALL}, containers on ${PEERS.network})`);
  console.log(`  ${PEERS.cell.padEnd(26)} ${(cell?.state ?? "not built").padEnd(10)} the cell that holds them`);
  for (const id of peerIds(PEERS.max)) {
    const c = all[peerCell(id)];
    if (!c) continue;
    const facts = isRunning(c) ? Object.fromEntries((peerStep(id, "peerfacts", { LAN_DEV }).stdout ?? "").split("\n").filter((l) => l.includes("=")).map((l) => [l.slice(0, l.indexOf("=")), l.slice(l.indexOf("=") + 1)])) : {};
    const serving = facts.serving ? `XenoNet running (${Math.round(Number(facts.rss_kb) / 1024)} MB), run ${facts.run}` : "XenoNet not running";
    console.log(`  ${peerCell(id).padEnd(26)} ${c.state.padEnd(10)} ${id}: ${facts.ip ?? "no address"}, ${serving}`);
  }
  if (isRunning(cell)) {
    const r = vmSh(PEERS.cell, "df -h / | tail -1; free -m | sed -n 2p").stdout?.trim().split("\n") ?? [];
    for (const l of r) say(l.replace(/\s+/g, " "));
  }
}

function peersDown() {
  ensureAdytum();
  const c = cells()[PEERS.cell];
  if (isRunning(c)) adytum(["stop", PEERS.cell]);
  say(`${PEERS.cell}: stopped (its peers with it; nothing is removed)`);
}

// Removes the peers' cells by name, containers first: never another cell.
function peersRm() {
  ensureAdytum();
  const all = cells();
  const present = PEER_CELLS.filter((n) => all[n]);
  for (const name of present) {
    step(name);
    adytum(["rm", name]);
  }
  step(`Removed ${present.join(", ") || "no peers' cells"}.`);
}

const peers = async ([sub = "status", ...rest], flags) => {
  const commands = { up: peersUp, form: peersForm, check: peersCheck, status: peersStatus, down: peersDown, rm: peersRm };
  const f = commands[sub] ?? fail(`peers takes ${Object.keys(commands).join(", ")}`);
  await f(rest, flags);
};

function teardown(_ids, flags) {
  ensureAdytum();
  const all = cells();
  const present = LAB_CELLS.filter((n) => all[n]);
  if (!flags.yes) {
    console.log(present.length ? `This removes ${present.join(", ")}.` : "There are no lab cells.");
    console.log("Sign out inside each cell you signed in to first (README.md, Teardown). Then: npm run lab -- teardown --yes");
    return;
  }
  for (const name of present) {
    if (!isRunning(all[name])) continue;
    // Whether the files exist, never what's in them.
    const signedIn = inCell(name, ["sh", "-c", "test -e ~/.claude/.credentials.json -o -e ~/.codex/auth.json"], { capture: true, allowFail: true }).status === 0;
    if (signedIn && !flags.force) fail(`${name} still has a sign-in. Sign out inside it first (/logout in Claude Code, codex logout), or pass --force.`);
  }
  for (const name of present) {
    step(name);
    adytum(["rm", name]);
  }
  step(`Removed ${present.join(", ") || "no cells"}. Lima's cached images stay.`);
}

function help() {
  console.log(`npm run lab -- <command>   The XenoNet lab's cells (scripts/lab/README.md)

  status                         the lab's cells and their XenoNets
  build [ubuntu] [--ref R]       the golden copy: create, provision, stop
  clone vm1|vm2                  a working cell from the golden copy, set up and started
  up [vm…]                       start working cells
  down [vm…]                     stop them
  push [vm…] [--ref R]           XenoNet at a git ref (HEAD) into running cells, and restart it
  check [vm…] [--only C,…]       each cell's checks (health, the loopback block, names, root),
                                 then the transport checks across vm1 and vm2:
                                 ${CHECKS.map((c) => c.id).join(", ")}
                                 then Xenolith's across the cells:
                                 ${XCHECKS.map((c) => c.id).join(", ")}
                                 --only runs just the checks named
  teardown [--yes]               remove the lab's cells, by name

A transport check that waits on phase 5 code says "not in this build yet",
and one that needs a network says what the owner runs; neither fails.`);
}

const COMMANDS = { status, build, clone, up, down, push, check, peers, teardown, help };

function parse(argv) {
  const flags = {};
  const rest = [];
  for (let i = 0; i < argv.length; i++) {
    const a = argv[i];
    if (a === "-h" || a === "--help") flags.help = true;
    else if (a.startsWith("--")) {
      const [k, v] = a.slice(2).split(/=(.*)/s);
      if (v !== undefined) flags[k] = v;
      else if (["ref", "only"].includes(k)) flags[k] = argv[++i];
      else flags[k] = true;
    } else rest.push(a);
  }
  return { name: rest[0] ?? "help", args: rest.slice(1), flags };
}

const { name, args, flags } = parse(process.argv.slice(2));
const command = flags.help ? help : COMMANDS[name];
try {
  if (!command) fail(`no command "${name}". npm run lab -- help lists them.`);
  await command(args, flags);
} catch (err) {
  if (!(err instanceof LabError)) throw err;
  console.error(`lab: ${err.message}`);
  process.exitCode = 1;
}
