// The panels whose requests fail or come back late (src/modals.js).
import { test, afterEach, mock } from "node:test";
import assert from "node:assert/strict";
import { fakePage } from "./harness/fake-page.js";
import { createModals } from "../src/modals.js";

afterEach(() => mock.timers.reset());

function modals() {
  const p = fakePage();
  const toasts = [];
  const m = createModals({ sfx() {}, toast: (...a) => toasts.push(a), select() {} });
  return { p, m, toasts, root: p.byId("modal"), panel: () => p.byId("modal").querySelector(".m-panel") };
}

test("a handoff sends the brief written for the app it goes to, once it's there", async () => {
  const { p, m, toasts, panel } = modals();
  void m.handoff({ id: "claude:a", app: "claude", title: "Refunds" });
  const ta = panel().querySelector(".brief");
  const send = panel().querySelector("[data-send]");
  const toCodex = p.take("/api/handoff");
  assert.deepEqual([send.disabled, ta.value], [true, ""], "nothing to send while it's written");
  await panel().click("[data-send]");
  assert.equal(p.requests.length, 0);

  void panel().click("[data-target]", { target: "claude" });
  const toClaude = p.take("/api/handoff");
  await toClaude.answer({ brief: "for Claude" });
  await toCodex.answer({ brief: "for Codex" });
  assert.deepEqual([ta.value, send.disabled], ["for Claude", false], "the late one, for the other app, is dropped");

  void panel().click("[data-target]", { target: "codex" });
  await p.take("/api/handoff").answer({ error: "Codex isn't connected" }, 503);
  const problem = panel().querySelector("[data-brief-error]");
  assert.deepEqual([ta.value, send.disabled, problem.hidden], ["", true, false]);
  assert.match(problem.innerHTML, /Codex isn&#39;t connected|Codex isn't connected/);
  void problem.querySelector("[data-again]").fire("click");
  await p.take("/api/handoff").answer({ brief: "for Codex" });
  assert.deepEqual([ta.value, send.disabled, problem.hidden], ["for Codex", false, true]);

  void panel().click("[data-send]");
  const sent = p.take("/api/handoff");
  assert.deepEqual(sent.body, { nodeId: "claude:a", target: "codex", brief: "for Codex" });
  await sent.fail();
  assert.deepEqual(toasts, [["Couldn't send the brief: XenoNet didn't answer", true]]);
});

test("a collision whose diffs can't be read says so, and can be asked for again", async () => {
  const { p, m, panel } = modals();
  void m.collision("claude:a", "codex:b");
  await p.take("/api/collision").fail();
  assert.match(panel().querySelector(".m-body").innerHTML, /XenoNet didn/);
  void panel().querySelector(".m-body").querySelector("[data-again]").fire("click");
  await p.take("/api/collision").answer({ error: "That needs this window's key" }, 403);
  assert.match(panel().querySelector(".m-body").innerHTML, /this window/);
});

test("the day's log and what happened while you were away: asked for, a failure shows; opened by themselves, it doesn't", async () => {
  const { p, m, root, panel } = modals();
  root.hidden = true;
  for (const [open, at] of [[(o) => m.dayLog(o), "/api/daylog"], [(o) => m.away(1, o), "/api/digest"]]) {
    const quiet = open({ quiet: true });
    await p.take(at).answer({ error: "XenoNet Service is restarting." }, 503);
    assert.equal(await quiet, null);
    assert.equal(root.hidden, true);
    void open();
    await p.take(at).answer({ error: "XenoNet Service is restarting." }, 503);
    assert.equal(root.hidden, false);
    assert.match(panel().querySelector(".m-body").innerHTML, /Service is restarting/);
    m.close();
    p.wait(300);
  }
});
