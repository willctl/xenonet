// The A2A agents XenoNet calls, as the window shows them: which of them
// wait for you to sign in (src/a2a-out.js), and the Actors panel's rows and
// form (src/a2a-out-panel.js). An agent's name, its card and what it asks
// are its own words, from outside XenoNet. Registering itself is tested in
// Rust (crates/xenonet-service/tests/a2a_out.rs).
import { test } from "node:test";
import assert from "node:assert/strict";
import { createA2aOut, saysHtml, signedInWords } from "../src/a2a-out.js";
import { agentHtml, newAgent, outboundRow, registerBody, slugFrom, untilWords, whoWords } from "../src/a2a-out-panel.js";

const NOW = 1_800_000_000_000;
const DAY = 24 * 3600e3;
const EVIL = `<img src=x onerror="alert(1)">`;
const scout = (over = {}) => ({
  id: "actor:scout",
  name: "Scout",
  card: "https://scout.example.com/.well-known/agent-card.json",
  interface: "https://scout.example.com/a2a",
  approvedHost: null,
  privateHost: null,
  agents: ["claude:a"],
  projects: ["atlas"],
  until: NOW + 9.5 * DAY,
  delegations: [
    { id: "dlg_1", agent: "claude:a", state: "done", at: NOW - 60e3 },
    { id: "dlg_2", agent: "claude:a", state: "asks-person", at: NOW - 30e3, question: "Sign in at https://scout.example.com/device" },
  ],
  ...over,
});
const shown = (over = {}) => ({ card: scout().card, name: "Scout", description: "Finds suppliers", skills: ["search"], host: "scout.example.com", interface: scout().interface, interfaceHost: "scout.example.com", sameHost: true, hash: "h", ...over });
const row = (a, canDecide = true) => outboundRow(a, { canDecide, title: (id) => `title of ${id}` }, NOW).html;

// A window whose service answers `list`, and what it keeps.
function world(list) {
  const kept = {};
  const w = { list, changes: 0, asked: [], storage: { getItem: (k) => kept[k] ?? null, setItem: (k, v) => (kept[k] = v) } };
  w.open = () =>
    createA2aOut({
      calls: { call: async (method, path) => (w.asked.push(`${method} ${path}`), w.refused ?? { ok: true, status: 200, code: null, data: { outbound: w.list } }) },
      onChange: () => w.changes++,
      storage: w.storage,
      now: () => NOW,
    });
  return w;
}

test("work that waits for you to sign in is listed until its agent's time runs out", async () => {
  const w = world([scout()]);
  const out = w.open();
  assert.deepEqual(out.waits(), [], "nothing before it's read");
  await out.refresh();
  assert.deepEqual(out.waits(), [{ id: "dlg_2", actor: "actor:scout", name: "Scout", session: "claude:a", text: "Sign in at https://scout.example.com/device", since: NOW - 30e3, again: false }]);
  assert.equal(w.changes, 1);
  w.list = [scout({ until: NOW })];
  await out.refresh();
  assert.deepEqual(out.waits(), []);
  w.refused = { ok: false, status: 0, code: "unreachable", data: {} };
  await out.refresh();
  assert.equal(out.agents.length, 1, "a service that's restarting takes nothing away");
  w.refused = { ok: false, status: 403, code: "yours", data: {} };
  await out.refresh();
  assert.equal(out.agents, null, "a window without the key has none");
});

test("a question the agent asks again, since the session read on too soon, is the one it was", async () => {
  const w = world([scout()]);
  const out = w.open();
  const at = async (over) => {
    w.list = [scout({ delegations: [{ ...scout().delegations[1], ...over }] })];
    await out.refresh();
    return out.waits().map(({ since, again }) => [NOW - since, again]);
  };
  assert.deepEqual(await at({}), [[30e3, false]]);
  assert.deepEqual(await at({ state: "working", at: NOW - 20e3 }), []);
  assert.deepEqual(await at({ at: NOW - 10e3 }), [[30e3, true]], "as long as it waited, and no news");
  assert.deepEqual(await at({ at: NOW - 5e3, question: "Now approve it on your phone" }), [[5e3, false]]);
  assert.deepEqual(await at({ state: "done", at: NOW - 4e3 }), []);
  assert.deepEqual(await at({ at: NOW - 3e3 }), [[3e3, false]]);
});

test("an answer older than the one that's shown changes nothing", async () => {
  const answers = [];
  const out = createA2aOut({ calls: { call: () => new Promise((resolve) => answers.push(resolve)) }, storage: { getItem: () => null, setItem() {} }, now: () => NOW });
  const ok = (state) => ({ ok: true, status: 200, code: null, data: { outbound: [scout({ delegations: [{ ...scout().delegations[1], state }] })] } });
  const refused = { ok: false, status: 403, code: "presence", data: {} };
  const [first, second] = [out.refresh(), out.refresh()];
  answers[1](ok("asks-person"));
  await second;
  answers[0](ok("working"));
  await first;
  assert.equal(out.waits().length, 1);
  // A change you called off takes nothing from a read before it.
  const [read, change] = [out.refresh(), out.register({})];
  answers[3](refused);
  assert.equal((await change).code, "presence");
  answers[2](ok("done"));
  await read;
  assert.equal(out.waits().length, 0);
});

test("one you dismissed stays away, after a reload too, until its agent asks something else", async () => {
  const w = world([scout()]);
  const out = w.open();
  await out.refresh();
  out.dismiss("dlg_2");
  assert.deepEqual(out.waits(), []);
  const again = w.open();
  await again.refresh();
  assert.deepEqual(again.waits(), []);
  w.list = [scout({ delegations: [{ ...scout().delegations[1], question: "Now approve it on your phone" }] })];
  await again.refresh();
  assert.deepEqual(again.waits().map((x) => x.text), ["Now approve it on your phone"]);
});

test("what the session is told once you've signed in has none of the agent's words", () => {
  const words = signedInWords({ id: "dlg_2", actor: "actor:scout", name: EVIL, text: EVIL });
  assert.equal(words, "I've signed in where actor:scout asked. Call delegate with actor actor:scout and delegation dlg_2 to read on.");
});

test("what an agent asks is shown as its own words, as text and never as a link", () => {
  const html = saysHtml({ actor: "actor:scout", text: `Go to https://scout.example.com/device ${EVIL}</blockquote><button data-yours>` });
  assert.match(html, /outside XenoNet[\s\S]*It says:<\/div><blockquote[^>]*>Go to https:\/\/scout\.example\.com\/device &lt;img/);
  assert.doesNotMatch(html, /<a |<img|<button/);
});

test("a row says who may hand it work, until when, and what waits for you first", () => {
  assert.equal(whoWords(scout()), "sessions in atlas and 1 other session");
  assert.equal(whoWords({ agents: "all", projects: [] }), "any session here");
  assert.equal(whoWords({ agents: ["a", "b"], projects: [] }), "2 sessions");
  assert.equal(whoWords({ agents: [], projects: [] }), "no session");
  assert.deepEqual([untilWords(NOW + 9.5 * DAY, NOW), untilWords(NOW + 1, NOW), untilWords(NOW, NOW)], ["10 days left", "under a day left", "ended"]);
  const html = row(scout());
  assert.match(html, /called at scout\.example\.com/);
  assert.ok(html.indexOf("waits for you to sign in") < html.indexOf(">done"), "the one that waits is first");
  assert.match(html, /for «title of claude:a»/);
  assert.doesNotMatch(html, /device/, "what it asks is in Needs you, marked as its own");
  assert.match(row(scout(), false), /data-ac-ao-remove="actor:scout"[^>]*disabled/);
  assert.match(row(scout({ until: NOW - 1 })), /ended[\s\S]*Renew…/);
});

test("an agent's own words are escaped and cut short", () => {
  assert.doesNotMatch(row(scout({ name: EVIL })), /<img/);
  const html = agentHtml({ ...newAgent(), shown: shown({ name: EVIL, description: EVIL + "x".repeat(5000), skills: [EVIL], host: EVIL, interface: EVIL, interfaceHost: EVIL, sameHost: false }) });
  assert.doesNotMatch(html, /<img/);
  assert.ok(html.length < 6000);
  assert.doesNotMatch(agentHtml({ ...newAgent(), card: `"${EVIL}` }), /<img/);
});

test("the form asks about another host only when the card names one, and has your projects to pick", () => {
  assert.doesNotMatch(agentHtml({ ...newAgent(), shown: shown() }), /data-ac-ao-host/);
  const html = agentHtml({ ...newAgent(), shown: shown({ interfaceHost: "api.example.net", sameHost: false }) }, { projects: ["atlas", "ledger"] });
  assert.match(html, /data-ac-ao-host aria-pressed="false">Call it at api\.example\.net</, "off until you allow it");
  assert.match(html, /data-ac-ao-project="ledger" aria-pressed="false"/);
  assert.match(html, /type="password" data-ac-ao-token/);
  // A name the grant can't hold is there to see, and can't be picked.
  const odd = agentHtml({ ...newAgent(), shown: shown() }, { projects: ["atlas", "My App"] });
  assert.match(odd, /<button class="toggle " disabled aria-pressed="false">My App<\/button>[\s\S]*can be picked only when/);
  assert.doesNotMatch(html, /can be picked only when/);
  // One that's here already: as you approved it, its token kept only at the
  // same address.
  const again = newAgent(scout(), NOW);
  assert.deepEqual([again.slug, again.projects, again.sessions, again.days], ["scout", ["atlas"], "claude:a", 10]);
  assert.match(agentHtml({ ...again, shown: shown() }), /data-ac-ao-token placeholder="unchanged"/);
  assert.match(agentHtml({ ...again, shown: shown({ interface: "https://api.example.net/a2a" }) }), /data-ac-ao-token placeholder="if the agent gave you one"/);
  assert.equal(slugFrom("  Scout, the 2nd! "), "scout-the-2nd");
});

test("what's approved is what was shown and picked, and nothing by default", () => {
  const d = { ...newAgent(null, NOW), shown: shown(), slug: "scout", days: "30" };
  assert.match(registerBody(d, "").error, /whose sessions/);
  assert.deepEqual(registerBody({ ...d, projects: ["atlas"], sessions: "claude:a, codex:b" }, "tok").body, { slug: "scout", card: scout().card, hash: "h", agents: ["claude:a", "codex:b"], projects: ["atlas"], days: 30, token: "tok" });
  assert.deepEqual(registerBody({ ...d, everyone: true, privateHost: "nas.lan:8443" }, "").body, { slug: "scout", card: scout().card, hash: "h", privateHost: "nas.lan:8443", agents: "all", projects: "all", days: 30 });
  const other = { ...d, everyone: true, shown: shown({ interfaceHost: "api.example.net", sameHost: false }) };
  assert.match(registerBody(other, "").error, /another host than its card's/);
  assert.equal(registerBody({ ...other, hostOk: true }, "").body.approveHost, "api.example.net");
  assert.match(registerBody({ ...d, everyone: true, slug: "Scout!" }, "").error, /lowercase/);
  assert.match(registerBody({ ...d, everyone: true, days: "400" }, "").error, /1 to 365 days/);
  assert.match(registerBody({ ...d, everyone: true }, "", () => true).error, /calls already/);
  assert.ok(registerBody({ ...d, everyone: true, again: "actor:scout" }, "", () => true).body, "the one you're changing is its own");
});
