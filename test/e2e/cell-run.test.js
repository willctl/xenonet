// End to end: a run in a cell on the map (docs/design/confinement.md, "A run
// in a cell"), on a real XenoNet Dev, the test instance with the demo's
// made-up data. The demo has one run in atlas-api, finished, with a rewritten
// file and a new one that were not applied. It is a session in its project
// with runsIn cell and the origin Cell; its node shows its state, last
// message, denials and files, the Diff view reads the change from the service,
// and Apply and Discard are yours (the button is marked, the driver has no
// action for either, and the test instance lets a real click through). What a
// cell made reaches the page as text: a file named like an image tag makes no
// element. The Start a session box offers a cell for Claude Code on this
// machine and not on another. No page errors.
// The window stays hidden; XENONET_E2E_SHOW=inactive shows it to watch.
import { test, before, after } from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import net from "node:net";
import os from "node:os";
import path from "node:path";
import { xenonet } from "../harness/control.js";
import { limit } from "../harness/software.js";

const port = await new Promise((resolve) => {
  const probe = net.createServer().listen(0, "127.0.0.1", () => {
    const { port } = probe.address();
    probe.close(() => resolve(port));
  });
});
const s = xenonet("test", { port });
const world = path.join(fs.realpathSync.native(os.tmpdir()), `xenonet-demo-${port}`);
const runs = path.join(world, "state", "cells", "runs");
const atlas = path.join(world, "home", "Projects", "atlas-api");
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const EVIL = "<img src=x onerror=alert(1)>";

before(async () => {
  await s.launch({ show: process.env.XENONET_E2E_SHOW ?? "hidden" });
}, { timeout: limit(180000) });
after(async () => {
  await s.quit().catch(() => {});
  fs.rmSync(world, { recursive: true, force: true, maxRetries: 10 });
});

async function until(fn, ms = 10000) {
  const end = Date.now() + ms;
  let got;
  while (!(got = await fn()) && Date.now() < end) await sleep(150);
  return got;
}
async function clickAt(at, what) {
  assert.ok(at, `${what} is on the page`);
  await s.driver("settled");
  return s.input({ click: at });
}
const find = async (query) => (await s.driver("find", { query, kind: "session" })).nodes?.find((n) => n.runsIn === "cell");
const cell = () => s.driver("cellRun", "read");
// A file written by hand under the state folder reaches the map when the folder's watch hears
// of it, which a busy Mac can hold back for tens of seconds: ask for the map now.
const rescan = () => s.eval('await fetch("/api/projects/rescan", { method: "POST" }); return true');

test("the demo's run in a cell is a session in atlas-api with origin Cell, its state, last message, denial and files", { timeout: limit(60000) }, async () => {
  const run = await until(() => find("tighten the refund helper"));
  assert.ok(run, "the run is on the map");
  assert.equal(run.app, "claude");
  assert.equal(run.project, "atlas-api");
  await s.driver("select", run.id);
  const c = await until(async () => ((await cell()).state ? await cell() : null));
  assert.match(c.state, /Finished/);
  assert.match(c.last, /Made refund\(\) take the order/);
  assert.deepEqual(c.denied, ["Bash"]);
  assert.deepEqual(c.files.map((f) => `${f.kind} ${f.path}`).sort(), ["added src/orders/refunds.test.ts", "changed src/orders/refunds.ts"]);
  const inspector = await s.eval('return document.querySelector("#inspector").textContent');
  assert.match(inspector, /origin\s*Cell/i);
  assert.equal(await s.eval('return !!document.querySelector("#inspector [data-action=message]")'), false, "a run in a cell is never sent a message");
  assert.equal(await s.eval('return !!document.querySelector("#inspector [data-rename]")'), false, "nor renamed");
});

test("what a cell made reaches the page as text: a file named like an image tag makes no element", { timeout: limit(60000) }, async () => {
  const id = "cell_0190d3e0-0000-7000-8000-00000000e711";
  fs.mkdirSync(path.join(runs, id), { recursive: true });
  fs.writeFileSync(
    path.join(runs, id, "record.json"),
    JSON.stringify({
      id, app: "claude", confined: "cell", folder: atlas, project: atlas, prompt: `rename things ${EVIL}`, state: "finished", outcome: "denied", at: Date.now() - 60000, ended: Date.now() - 30000,
      last: `Done ${EVIL}`, denied: [EVIL], changes: { added: [`${EVIL}.md`], changed: [], removed: [] }, result: path.join(world, "nowhere"),
    }),
  );
  await rescan();
  const run = await until(() => find("rename things"));
  assert.ok(run, "the made-up record is on the map");
  await s.driver("select", run.id);
  const c = await until(async () => ((await cell()).files.length ? await cell() : null));
  assert.deepEqual(c.files.map((f) => f.path), [`${EVIL}.md`]);
  assert.equal(c.last, `Done ${EVIL}`);
  assert.deepEqual(c.denied, [EVIL]);
  assert.equal(c.elements.includes("img"), false, `no img element: ${c.elements}`);
  assert.equal(await s.eval('return document.querySelectorAll("#inspector img, #feed img, #inspector [onerror]").length'), 0);
  // The diff reads from the service; there is no result here, so it says why, as text too.
  await s.driver("cellRun", "diff");
  const d = await until(async () => ((await cell()).error ? await cell() : null));
  assert.ok(d.error, "the diff's refusal is shown");
  assert.equal(await s.eval('return document.querySelectorAll("#inspector img").length'), 0);
  fs.rmSync(path.join(runs, id), { recursive: true, force: true });
  await rescan();
  assert.ok(await until(async () => !(await find("rename things"))), "gone from the map when its record is");
});

test("the Diff view reads the change from the service; Apply and Discard are yours, ask twice, and do what they say", { timeout: limit(90000) }, async () => {
  const run = await find("tighten the refund helper");
  await s.driver("select", run.id);
  let c = await until(async () => ((await cell()).at.diff ? await cell() : null));
  assert.ok(c.at.diff && c.at.apply && c.at.discard, JSON.stringify(c.at));
  c = await s.driver("cellRun", "diff");
  const diff = await until(async () => ((await cell()).diff.open ? await cell() : null));
  const byPath = Object.fromEntries(diff.diff.files.map((f) => [f.path, f.text]));
  assert.match(byPath["src/orders/refunds.ts"], /-export function refund\(\) \{\}/);
  assert.match(byPath["src/orders/refunds.ts"], /\+  return \{ orderId, cents \};/);
  assert.match(byPath["src/orders/refunds.test.ts"], /\+import \{ refund \} from/);
  // A long line wraps inside its own box: it is taller than a row, and nothing of it is hidden
  // to the right (the block doesn't scroll sideways for it).
  const wrapped = await s.eval(`
    const pre = document.querySelector("#insp-cell .cell-diff");
    const row = document.createElement("span");
    row.className = "cell-line add";
    row.textContent = "+" + " ".repeat(400) + "tail_of_a_very_long_line_" + "x".repeat(300);
    pre.append(row);
    const one = pre.querySelector(".cell-line").getBoundingClientRect().height;
    return { one, long: row.getBoundingClientRect().height, wider: pre.scrollWidth > pre.clientWidth, over: row.scrollWidth > row.clientWidth };`);
  assert.ok(wrapped.long > wrapped.one * 2, JSON.stringify(wrapped));
  assert.equal(wrapped.wider || wrapped.over, false, JSON.stringify(wrapped));
  // The driver has no action for either, and the buttons are marked.
  await assert.rejects(s.driver("cellRun", "apply"), /takes read or diff/);
  assert.equal(await s.eval('return [...document.querySelectorAll("#insp-cell [data-cell-action=apply], #insp-cell [data-cell-action=discard]")].every((b) => b.hasAttribute("data-yours"))'), true);
  // Nothing has been written yet; the first press only asks.
  const refunds = path.join(atlas, "src", "orders", "refunds.ts");
  assert.match(fs.readFileSync(refunds, "utf8"), /^export function refund\(\) \{\}/);
  await clickAt(c.at.apply, "Apply");
  c = await until(async () => ((await cell()).at["apply-confirm"] ? await cell() : null));
  assert.ok(c, "a second press is asked for");
  assert.match(fs.readFileSync(refunds, "utf8"), /^export function refund\(\) \{\}/, "asking wrote nothing");
  await clickAt(c.at["apply-confirm"], "Write it into your folder");
  const done = await until(async () => ((await cell()).said.length ? await cell() : null));
  assert.ok(done.said.some((l) => /Applied/.test(l)), JSON.stringify(done.said));
  assert.match(fs.readFileSync(refunds, "utf8"), /return \{ orderId, cents \}/);
  assert.ok(fs.existsSync(path.join(atlas, "src", "orders", "refunds.test.ts")));
  // The record says it's applied, and the node says so.
  assert.ok(await until(async () => /applied/.test((await cell()).state ?? "")), "the node says it was applied");
  assert.equal((await cell()).at.apply, undefined, "there is nothing left to apply");
  // Discard it: the record and result go, and so does the node.
  await clickAt((await cell()).at.discard, "Discard");
  c = await until(async () => ((await cell()).at["discard-confirm"] ? await cell() : null));
  await clickAt(c.at["discard-confirm"], "Remove it for good");
  assert.ok(await until(async () => !(await find("tighten the refund helper"))), "the run is gone from the map");
  assert.deepEqual(fs.readdirSync(runs).filter((n) => n.startsWith("cell_")), []);
  assert.deepEqual(fs.existsSync(path.join(world, "state", "cells", "results")) ? fs.readdirSync(path.join(world, "state", "cells", "results")) : [], []);
  const logs = await s.logs({ level: "error" });
  assert.deepEqual(logs.entries.filter((e) => e.source === "page"), []);
});

test("Start a session offers a cell for Claude Code and Codex on this machine, with each one's own words, and not on another machine or for another app", { timeout: limit(60000) }, async () => {
  const done = await s.simulate("net-founder", {});
  assert.equal(done.ok, true, JSON.stringify(done));
  const network = () => s.driver("network", "read");
  assert.ok(await until(async () => (await network()).hosts?.some((x) => x.id === "laptop" && x.online)), "the made-up network is there");
  await s.driver("network", "open");
  let { network: n } = await s.driver("network", "start", { prompt: "Tidy the billing tests" });
  const here = n.session.hosts[0];
  ({ network: n } = await s.driver("network", "start", { host: here, prompt: "Tidy the billing tests" }));
  assert.ok(await until(async () => (await network()).session?.armed), "armed");
  assert.ok((await network()).session.at.confine.cell, "a cell is offered here, for Claude Code");
  assert.match((await network()).session.cellNote, /Claude Code's own sandbox inside it/);
  assert.doesNotMatch((await network()).session.cellNote, /OpenAI/);
  // Codex's words say what is different: no network for its commands, a readable cell, ChatGPT's usage limits in place of API cost (or a key that bills).
  ({ network: n } = await s.driver("network", "start", { host: here, app: "codex", prompt: "Tidy the billing tests" }));
  await until(async () => (await network()).session?.app === "codex");
  assert.ok((await network()).session.at.confine.cell, "a cell is offered for Codex too");
  const note = (await network()).session.cellNote;
  assert.match(note, /Codex's own sandbox inside it/);
  assert.match(note, /no network/);
  assert.match(note, /read the whole VM/);
  assert.match(note, /ChatGPT subscription/);
  assert.match(note, /usage limits/);
  assert.match(note, /your own Codex shares/);
  assert.match(note, /OpenAI API key/);
  assert.match(note, /bills/);
  assert.match(note, /xenonet runs sign-in --app codex/);
  // Not for an app with no way in a cell.
  ({ network: n } = await s.driver("network", "start", { host: here, app: "grok", prompt: "Tidy the billing tests" }));
  await until(async () => (await network()).session?.app === "grok");
  assert.equal((await network()).session.at.confine.cell, undefined, "not for an app with no way in a cell");
  ({ network: n } = await s.driver("network", "start", { host: "laptop", app: "claude", prompt: "Tidy the billing tests" }));
  await until(async () => (await network()).session?.host === "laptop");
  assert.equal((await network()).session.at.confine.cell, undefined, "not on another machine");
  await s.driver("network", "close");
});
