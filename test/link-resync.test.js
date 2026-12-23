import { test } from "node:test";
import assert from "node:assert/strict";
import { eventStream, mapReader } from "../src/link-resync.js";

// A stream over made-up EventSources: `made` has each, which the test opens,
// fails or sends an event on, and `timers` what waits to run.
function page(opts = {}) {
  const seen = [];
  const made = [];
  const timers = [];
  const make = () => {
    const heard = {};
    const s = { closed: false, close: () => (s.closed = true), addEventListener: (type, fn) => (heard[type] ??= []).push(fn), fire: (type, e = {}) => heard[type]?.forEach((fn) => fn(e)) };
    made.push(s);
    return s;
  };
  const stream = eventStream("/api/events", { state: (s) => seen.push(s), resync: () => seen.push("resync"), ...opts, make, later: (fn, ms) => (timers.push({ fn, ms }), fn), cancel: (fn) => timers.splice(0, timers.length, ...timers.filter((t) => t.fn !== fn)) });
  return { seen, made, timers, stream, next: () => timers.shift().fn() };
}

test("the console reads everything again when the stream comes back, not on the first open", () => {
  const p = page();
  p.made[0].fire("open");
  assert.deepEqual(p.seen, ["live"], "the first open has nothing to catch up on");
  p.made[0].fire("error");
  p.next();
  p.made[1].fire("open");
  assert.deepEqual(p.seen, ["live", "down", "live", "resync"], "events missed while the service was away");
  p.made[1].fire("open");
  assert.equal(p.seen.filter((s) => s === "resync").length, 1, "once per outage");
});

test("a page that was loading as the service came back catches up on the first open", () => {
  const p = page({ behind: true });
  p.made[0].fire("open");
  assert.deepEqual(p.seen, ["live", "resync"]);
});

test("a stream that fails is let go and made again, a moment later each time, with everything it was heard for", () => {
  const p = page();
  const graphs = [];
  p.stream.addEventListener("graph", (e) => graphs.push(e.data));
  p.made[0].fire("open");
  const waits = [];
  for (let i = 0; i < 5; i++) {
    p.made[i].fire("error");
    assert.equal(p.made[i].closed, true);
    assert.equal(p.timers.length, 1);
    waits.push(p.timers[0].ms);
    p.next();
  }
  assert.deepEqual(waits, [500, 1000, 2000, 4000, 4000]);
  p.made[0].fire("open");
  assert.equal(p.seen.at(-1), "down", "one it let go has no say");
  p.made[5].fire("open");
  p.made[5].fire("graph", { data: "new" });
  assert.deepEqual(graphs, ["new"]);
  p.made[5].fire("error");
  assert.equal(p.timers[0].ms, 500, "the next outage starts over");
});

test("told the service is back, it doesn't wait its turn, and catches up", () => {
  const p = page();
  p.made[0].fire("open");
  p.made[0].fire("error");
  p.stream.restart();
  assert.deepEqual([p.made.length, p.timers.length], [2, 0]);
  p.made[1].fire("open");
  // A stream that never dropped is made again all the same.
  p.stream.restart();
  assert.equal(p.made[1].closed, true);
  p.made[2].fire("open");
  assert.deepEqual(p.seen, ["live", "down", "live", "resync", "live", "resync"]);
});

test("the map is read again until it comes whole, and only the newest read answers", async () => {
  const graph = { nodes: [] };
  const live = { sessions: [] };
  const answers = { "/api/graph": [{ ok: false, body: { error: "XenoNet Service is restarting." } }, { ok: true, body: { error: "odd" } }, { ok: true, body: graph }], "/api/live": [] };
  const waits = [];
  const request = async (url) => {
    const a = answers[url].shift() ?? { ok: true, body: live };
    return { ok: a.ok, json: async () => a.body };
  };
  const readMap = mapReader({ request, sleep: async (ms) => void waits.push(ms) });
  assert.deepEqual(await readMap(), [graph, live]);
  assert.deepEqual(waits, [500, 1000]);

  answers["/api/graph"].push({ ok: true, body: { nodes: ["old"] } }, { ok: true, body: { nodes: ["new"] } });
  const [first, second] = await Promise.all([readMap(), readMap()]);
  assert.deepEqual([first, second[0].nodes], [null, ["new"]]);
});
