// Which working sessions the map joins with an arc (src/sync-arcs.js).
import { test } from "node:test";
import assert from "node:assert/strict";
import { syncPairs } from "../src/sync-arcs.js";

const ids = (n, home = "p") => Array.from({ length: n }, (_, i) => `${home}:${String(i).padStart(3, "0")}`);
const homeOf = (id) => id.split(":")[0];
const keys = (pairs) => new Set(pairs.map((p) => p.join("|")));

test("one session has no arc, two have one, and more have one each", () => {
  assert.deepEqual([1, 2, 3, 4, 200].map((n) => syncPairs(ids(n), homeOf).length), [0, 1, 3, 4, 200]);
});

test("every session is joined to another in its own project, and one in none isn't", () => {
  const all = [...ids(5, "a"), "none:000", ...ids(2, "b"), ...ids(1, "c")];
  let asked = 0;
  const pairs = syncPairs(all, (id) => (asked++, homeOf(id) === "none" ? null : homeOf(id)));
  assert.equal(asked, all.length, "each one's project is looked up once");
  assert.ok(pairs.every(([x, y]) => x !== y && homeOf(x) === homeOf(y)));
  assert.deepEqual([...new Set(pairs.flat())].sort(), [...ids(5, "a"), ...ids(2, "b")]);
});

test("one that goes takes its two arcs and leaves one, whatever order they come in", () => {
  const before = keys(syncPairs(ids(20), homeOf));
  assert.deepEqual(keys(syncPairs(ids(20).reverse(), homeOf)), before);
  const after = keys(syncPairs(ids(20).filter((id) => id !== "p:007"), homeOf));
  assert.deepEqual([...before].filter((k) => !after.has(k)), ["p:006|p:007", "p:007|p:008"]);
  assert.deepEqual([...after].filter((k) => !before.has(k)), ["p:006|p:008"]);
});
