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
//
// It never signs in to anything and never reads a sign-in: the owner signs
// in inside each cell (README.md, "Signing in"). It never joins a machine
// to a network either: that's the owner's too (README.md, "The transport
// checks").
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { randomUUID } from "node:crypto";
import { spawn, spawnSync } from "node:child_process";
import { fileURLToPath } from "node:url";
import { BASES, VMS, LAB_CELLS, WALL, NETWORK, SIZE, DEMO_PORT, REAL_PORT, LAN_DEV, LAB_USER, adytumPin, labPaths, envFileText, guestScript, shq } from "./config.mjs";
import { reposScript } from "./fixtures.mjs";
import { CHECKS, HEAL, UDP_PORT, addrsOf, nonce, runCheck } from "./transport.mjs";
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
function adytum(args, opts) {
  const r = run(paths.adytum, args, opts);
  if (args[0] === "exec" && typeof r.stderr === "string") r.stderr = r.stderr.replace(EXEC_STATUS, "");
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
      if (LAB_CELLS.includes(c.name)) out[c.name] = c;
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

// What the transport checks (transport.mjs) do in the cells.
function transportCtx(both) {
  const cellOf = (id) => VMS[id].cell;
  const json = (s) => {
    try {
      return JSON.parse(s);
    } catch {
      return null;
    }
  };
  const lines = (s) => String(s ?? "").split("\n").map(json).filter(Boolean);
  const g = (id, name, vars = {}, opts = {}) => guest(cellOf(id), name, vars, { capture: true, allowFail: true, ...opts });
  const vars = ({ session, project, calls = [], register = true, end = false }) => ({ SESSION: session, PROJECT: project, CALLS: JSON.stringify(calls), REGISTER: register ? "1" : "0", END: end ? "1" : "0" });
  const lan = (id) => addrsOf(g(id, "lanaddrs").stdout ?? "");
  const answering = (id) => g(id, "answering", {}, { timeout: 90000 });
  const subjects = {};
  return {
    both,
    lanDev: LAN_DEV,
    hostAddr: (id) => String(g(id, "hostaddr").stdout ?? "").split("\n").filter(Boolean),
    sleep: (ms) => new Promise((r) => setTimeout(r, ms)),
    session: () => randomUUID(),
    // The commits a cell's XenoNet was built from, or ("here") this checkout's.
    subjects: (id) => (subjects[id] ??= String((id === "here" ? run("git", ["log", "--format=%s", "-n", "5000"], { cwd: REPO, capture: true, allowFail: true }) : g(id, "subjects")).stdout ?? "").split("\n").filter(Boolean)),
    state: (id) => json(g(id, "netstate").stdout),
    standin: (id, o) => lines(g(id, "standin", vars(o), { timeout: 200000 }).stdout),
    standinLater: (id, o) => {
      const p = later(cellOf(id), "standin", vars(o));
      return { ready: p.waitFor(/"ready":true/), done: p.done.then((r) => lines(r.stdout)) };
    },
    lanAddrs: lan,
    nft: (id, text) => asRoot(cellOf(id), text ? `printf %s ${shq(Buffer.from(text).toString("base64"))} | base64 -d | nft -f -` : HEAL),
    // The Mac's clock plus the offset, with NTP off; null puts the Mac's
    // time back and NTP on.
    clock: (id, offset) => asRoot(cellOf(id), offset == null ? `date -s @${Math.round(Date.now() / 1000)} >/dev/null; timedatectl set-ntp true` : `timedatectl set-ntp false && date -s @${Math.round((Date.now() + offset) / 1000)} >/dev/null`),
    down: (id) => adytum(["stop", cellOf(id)], { capture: true }),
    up: (id) => {
      if (!isRunning(cells()[cellOf(id)])) adytum(["start", cellOf(id)], { capture: true });
      answering(id);
    },
    service: (id, verb) => {
      if (verb !== "start") return g(id, "stopreal");
      g(id, "startreal");
      answering(id);
    },
    // XenoNet's state dir, copied aside, put back from the copy, or the
    // copy dropped.
    snapshot: (id, what) => {
      const dir = "$HOME/.local/state/xenonet";
      const cmd = { save: `rm -rf ${dir}.lab-copy && cp -a ${dir} ${dir}.lab-copy`, restore: `test -d ${dir}.lab-copy && rm -rf ${dir} && cp -a ${dir}.lab-copy ${dir}`, drop: `rm -rf ${dir}.lab-copy` }[what];
      if (vmSh(cellOf(id), cmd).status !== 0) fail(`${id}: couldn't ${what} XenoNet's state dir`);
    },
    // One of the lab's relays (guest.sh's relay step), started in a cell: its URL.
    relay: (id, name) => {
      const r = g(id, "relay", { RELAY_VERSION: VERSIONS["iroh-relay"], RELAY: name }, { timeout: 30 * 60000 });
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
      const ca = (g("vm1", "relayca").stdout ?? "").match(/^ca=(\S+)$/m)?.[1];
      if (!ca) fail("vm1: the lab's relay CA isn't there");
      for (const id of ids) if (/^changed$/m.test(g(id, "trustca", { CA_PEM: ca }).stdout ?? "")) answering(id);
    },
    ownRelay: (id, url, add) => g(id, "ownrelay", { URL: url, ADD: add ? "1" : "0" }),
    // A packet capture of the lab's LAN in a cell, as root: "start" says
    // whether it runs (false without tcpdump); "stop" ends it and says how
    // many bytes it caught and whether `text` was among them, then deletes it.
    capture: (id, verb, text = "") => {
      const file = "/tmp/xenonet-lab-check.pcap";
      if (verb === "start") return asRoot(cellOf(id), `command -v tcpdump >/dev/null || exit 3; rm -f ${file}; setsid nohup tcpdump -i ${LAN_DEV} -U -s 0 -w ${file} >/dev/null 2>&1 < /dev/null & sleep 1; pgrep -f 'tcpdump -i ${LAN_DEV}' >/dev/null`).status === 0;
      const out = asRoot(cellOf(id), `pkill -f 'tcpdump -i ${LAN_DEV}' || true; sleep 1; echo "bytes=$(stat -c %s ${file} 2>/dev/null || echo 0)"; echo "found=$(grep -a -F -c -- ${shq(text || "-")} ${file} 2>/dev/null || echo 0)"; rm -f ${file}`).stdout ?? "";
      return { bytes: Number(out.match(/^bytes=(\d+)$/m)?.[1] ?? 0), found: text !== "" && Number(out.match(/^found=(\d+)$/m)?.[1] ?? 0) > 0 };
    },
    doctor: (id) => vmSh(cellOf(id), "~/.local/bin/xenonet doctor --json").stdout ?? "",
    logs: (id) => vmSh(cellOf(id), "~/.local/bin/xenonet logs --json").stdout ?? "",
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

const COMMANDS = { status, build, clone, up, down, push, check, teardown, help };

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
