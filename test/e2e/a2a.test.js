// End to end: A2A agents through the actor gateway, on XenoNet Dev's test
// instance, whose data is made up. The switch in the Actors panel is off
// until the window turns it on; a program without the window's key can't;
// once the gateway has an address the panel shows the Agent Card's; and
// Connect… on an actor gives an A2A agent the card's address and its token
// as a bearer. The protocol itself is tested in Rust
// (crates/xenonet-service/src/a2a). And the agents XenoNet calls: one of them
// in the panel, the card preview's refusals in its form, and its ask that
// you sign in, in Needs you; registering one needs your presence, so
// crates/xenonet-service/tests/a2a_out.rs has that. The window stays hidden;
// XENONET_E2E_SHOW=inactive shows it to watch.
//
//   npm run test:e2e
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

const shoot = (name, body) => async () => {
  try {
    await body();
  } catch (err) {
    const shot = await s.screenshot({ name: `e2e-${name}`, inline: false }).catch(() => null);
    if (shot) err.message += `\n(screenshot: ${shot.file})`;
    throw err;
  }
};

// A call from XenoNet's own page, with its key, as the Actors panel makes
// them.
const fromWindow = (code) =>
  s.eval(`return (async () => {
    const key = await window.xenonetDesktop.windowKey();
    const call = async (method, path, body) => {
      const r = await fetch(path, { method, headers: { "x-xenonet-window": key, ...(body ? { "content-type": "application/json" } : {}) }, ...(body ? { body: JSON.stringify(body) } : {}) });
      return { status: r.status, body: await r.json() };
    };
    ${code}
  })()`);
const click = (sel) => s.eval(`return (() => { const b = document.querySelector(${JSON.stringify(sel)}); if (!b || b.disabled) return false; b.click(); return true; })()`);
const text = (sel) => s.eval(`return document.querySelector(${JSON.stringify(sel)})?.innerText ?? null`);
const until = async (fn, ms = 8000) => {
  const end = Date.now() + ms;
  for (;;) {
    const got = await fn();
    if (got) return got;
    if (Date.now() > end) return got;
    await new Promise((r) => setTimeout(r, 150));
  }
};

before(async () => {
  // The gateway checks its address on this computer alone.
  process.env.XENONET_GATEWAY_PROBE = "local";
  await xenonet("test").quit();
  await s.launch({ show: process.env.XENONET_E2E_SHOW ?? "hidden" });
}, { timeout: limit(180000) });

after(async () => {
  if (process.env.XENONET_E2E_KEEP === "1") return;
  await s.quit().catch(() => {});
  fs.rmSync(path.join(fs.realpathSync.native(os.tmpdir()), `xenonet-demo-${port}`), { recursive: true, force: true, maxRetries: 10 });
});

test("A2A is off until the window turns it on; the card's address comes with the gateway's; Connect… gives an A2A agent the card and its token", { timeout: limit(90000) }, shoot("a2a", async () => {
  // Off, and only the window may look or change it.
  // A key that isn't the window's is no credential at all, whatever else
  // comes with it.
  assert.equal((await s.fetch(`/api/a2a`, { method: "POST", headers: { "content-type": "application/json", "x-xenonet-window": "not-its-key" }, body: JSON.stringify({ on: true }) })).status, 401);
  const before = await fromWindow(`return await call("GET", "/api/a2a");`);
  assert.deepEqual([before.status, before.body.on, before.body.card], [200, false, null]);
  await s.driver("command", "actors");
  assert.equal(await until(() => s.eval(`return document.querySelector("[data-ac-a2a]")?.dataset.state ?? null`)), "off");
  assert.match((await text("[data-ac-a2a]")) ?? "", /Let A2A agents reach XenoNet[\s\S]*Each A2A agent is an actor with its own token and scopes/);
  // On, from the panel: with no gateway address yet, no card's either.
  assert.equal(await click("[data-ac-a2a-on]"), true);
  assert.equal(await until(() => s.eval(`return document.querySelector("[data-ac-a2a]")?.dataset.state === "on" || null`)), true);
  assert.match((await text("[data-ac-a2a]")) ?? "", /comes with the gateway's/);
  assert.equal((await fromWindow(`return await call("GET", "/api/a2a");`)).body.on, true);
  // The gateway at an address of your own: the card is there.
  const set = await fromWindow(`return await call("POST", "/api/actors/gateway", { on: true, tunnel: { kind: "own", host: "https://XenoNet.Example.com/" } });`);
  assert.equal(set.status, 200);
  await s.input({ keys: "Escape" });
  await s.driver("command", "actors");
  const card = await until(() => text("[data-ac-a2a-card]"));
  assert.equal(card, "https://xenonet.example.com/.well-known/agent-card.json");
  // Connect… on an actor of your own, as an A2A agent: its token, masked,
  // and the card's address.
  const plover = await fromWindow(`return await call("POST", "/api/actors", { schema: "actor/registration/v1", name: "Plover", capabilities: ["message-agents"], heartbeatMs: 60000 });`);
  assert.equal(plover.status, 201);
  assert.equal(await until(() => click('[data-ac-gateway="actor:plover"]')), true);
  assert.equal(await until(() => click('[data-ac-gateway-make="actor:plover"][data-ac-kind="a2a"]')), true);
  assert.match((await until(() => text("[data-ac-token-text]"))) ?? "", /^xenonet_gateway_•+$/);
  assert.equal(await s.eval(`return /xenonet_gateway_[A-Za-z0-9_-]{64,}/.test(document.documentElement.outerHTML)`), false);
  assert.match((await text(".ac-steps")) ?? "", /Agent Card URL[\s\S]*https:\/\/xenonet\.example\.com\/\.well-known\/agent-card\.json[\s\S]*Authorization: Bearer <token>/);
  await click("[data-ac-done]");
  await s.input({ keys: "Escape" });
  // Off again; the gateway too.
  assert.equal((await fromWindow(`return await call("POST", "/api/a2a", { on: false });`)).body.on, false);
  await fromWindow(`return await call("POST", "/api/actors/gateway", { on: false, tunnel: null });`);
  await fromWindow(`return await call("DELETE", "/api/actors/plover");`);
  assert.equal((await s.driver("state")).errors, 0, JSON.stringify(await s.driver("errors")));
}));

test("an agent XenoNet calls is in the Actors panel, and one that wants you to sign in waits in Needs you until you dismiss it", { timeout: limit(90000) }, shoot("a2a-out", async () => {
  const visible = (sel) => s.eval(`return document.querySelector(${JSON.stringify(sel)})?.offsetParent != null`);
  assert.deepEqual(await s.driver("outboundAgents"), { canSee: true, agents: [] });
  const made = await s.simulate("a2a-sign-in");
  const key = `a2a:${made.delegation}`;
  // Its card in the strip opens Needs you, with the agent's words as text.
  assert.ok(await until(() => click("#alerts .a2a-need")), "a card in the strip");
  const waits = (await s.driver("needsYou")).items.find((it) => it.key === key);
  assert.deepEqual([waits.kind, waits.id, waits.title, waits.waitsWords, waits.row, waits.actions], ["a2a", made.a, "Scout", "asks you to sign in", true, ["show", "message", "dismiss"]]);
  assert.match((await text(`[data-key="${key}"]`)) ?? "", /An agent outside XenoNet[\s\S]*It says:[\s\S]*sign in at https:\/\/scout\.example\.com\/device/);
  assert.equal(await s.eval(`return document.querySelectorAll(".ny a").length`), 0);
  // I've signed in… writes to the session that handed it the work.
  assert.equal(await click(`[data-ny-message="${key}"]`), true);
  assert.equal((await s.driver("message")).to, made.a);
  assert.equal(await s.eval(`return document.querySelector("[data-msg-text]")?.value`), `I've signed in where actor:scout asked. Call delegate with actor actor:scout and delegation ${made.delegation} to read on.`);
  await s.input({ keys: "Escape" });
  // Its row in the panel, with its work.
  await s.driver("command", "actors");
  const row = await until(async () => (await s.driver("outboundAgents")).agents[0]?.row);
  assert.match(row ?? "", /Scout.*called at scout\.example\.com.*may hand it work.*30 days left.*waits for you to sign in/);
  // Adding one: a plain http address is refused with why, a private one
  // with a way to allow it, and nothing is approved by looking.
  const form = async () => (await s.driver("outboundAgents", "view")).view;
  const refused = async (address, why) => {
    const opened = await s.driver("outboundAgents", "open", { card: address });
    assert.deepEqual([opened.view.step, opened.view.typed.card, opened.view.error], ["card", address, null]);
    await s.input({ click: opened.view.at.look });
    const v = await until(async () => ((await form())?.error ? form() : null));
    assert.match(v?.error ?? "", why);
    return v;
  };
  assert.equal((await refused("http://scout.example.com", /https only/)).at.allowHost, null);
  assert.ok((await refused("https://127.0.0.1:9", /private or link-local/)).at.allowHost, "a host of your own can be allowed");
  assert.equal((await s.driver("outboundAgents")).agents.length, 1);
  await s.input({ keys: "Escape" });
  // Dismissed, it's out of both; and clear takes the agent away.
  await s.driver("needsYou", "dismiss", key);
  assert.ok(!(await s.driver("needsYou")).items.some((it) => it.key === key));
  assert.ok(await until(async () => !(await visible("#alerts .a2a-need"))), "and its card goes");
  await s.simulate("clear");
  assert.deepEqual((await s.driver("outboundAgents")).agents, []);
  assert.equal((await s.driver("state")).errors, 0, JSON.stringify(await s.driver("errors")));
}));
