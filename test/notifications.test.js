// Desktop's notifications (electron/notifications.js), with a stand-in for
// Electron's Notification.
import test from "node:test";
import assert from "node:assert/strict";
import { EventEmitter } from "node:events";
import { createRaise } from "../electron/notifications.js";

const note = (shown) => Object.assign(new EventEmitter(), { show: () => shown.push("shown") });

test("a notification the system refuses is logged, the same reason once", () => {
  const shown = [], failed = [];
  const raise = createRaise({ failed: (error) => failed.push(error) });
  const notes = [note(shown), note(shown), note(shown)];
  for (const n of notes) raise(n);
  assert.equal(shown.length, 3);
  notes[0].emit("failed", {}, "not signed");
  notes[1].emit("failed", {}, "not signed");
  assert.deepEqual(failed, ["not signed"]);
  notes[2].emit("failed", {}, "not allowed");
  assert.deepEqual(failed, ["not signed", "not allowed"]);
});

test("a notification stays held until it's clicked or closed", async () => {
  const raise = createRaise({ failed() {} });
  const refs = (() => {
    const made = [note([]), note([])];
    for (const n of made) raise(n);
    made[1].emit("close");
    return made.map((n) => new WeakRef(n));
  })();
  const { setFlagsFromString } = await import("node:v8");
  const { runInNewContext } = await import("node:vm");
  setFlagsFromString("--expose-gc");
  const gc = runInNewContext("gc");
  await new Promise((r) => setTimeout(r, 10));
  gc();
  assert.ok(refs[0].deref(), "the open one is kept");
  assert.equal(refs[1].deref(), undefined, "the closed one is let go");
  raise(note([])); // `raise` is what holds them
});
