// What waits on you as one queue (src/shared/needs-you.js): sessions waiting on a
// question or a permission, actors waiting on you, programs asking to be
// actors and asks for a gateway token, the longest wait first, each with
// what answers it; in a window without the key, only how many programs ask.
// The sessions, actors and programs are made up.
import { test } from "node:test";
import assert from "node:assert/strict";
import { needsYouQueue, queueOfSummary, countOf, waitsWords, order } from "../src/shared/needs-you.js";

const T = 1791230000000;
const session = (n, kind, since, more = {}) => ({ id: `claude:0190d3e0-0000-7000-8000-00000000000${n}`, app: "claude", title: `Session ${n}`, kind, text: `What about ${n}?`, since, ...more });
const actor = (slug, name, needsYou) => ({ id: `actor:${slug}`, name, kind: "agent", ...(needsYou ? { needsYou } : {}) });

test("the queue: everything that waits on you, the longest wait first, with what answers each", () => {
  const q = needsYouQueue({
    sessions: [session(1, "question", T + 3000), session(2, "permission", T + 1000), session(3, "review", T)],
    actors: [actor("wren", "Wren", { kind: "question", text: "Ship tonight?", since: T + 2000 }), actor("moth", "Moth"), { id: "actor:you", name: "You", kind: "human", needsYou: { kind: "question", text: "x", since: T } }],
    requests: [{ id: "req_1", name: "Heron", actor: "actor:heron", at: T + 4000, expiresAt: T + 604000 }],
    gatewayAsks: [{ id: "gw_1", name: "Muse", actor: "actor:muse", at: T + 500, expiresAt: T + 600500 }],
    canDecide: true,
  });
  assert.deepEqual(
    q.map((it) => [it.kind, it.title]),
    [["gateway", "Muse"], ["permission", "Session 2"], ["actor", "Wren"], ["question", "Session 1"], ["request", "Heron"]],
    "oldest first; a session ready for review, an actor that doesn't wait and you stay out",
  );
  assert.deepEqual(q.find((it) => it.kind === "question").actions, ["show", "open", "dismiss", "reply"], "the window with the key can answer a question as you");
  assert.deepEqual(q.find((it) => it.kind === "permission").actions, ["show", "open", "dismiss"], "a permission is answered in its own app");
  assert.deepEqual(q.find((it) => it.kind === "actor").actions, ["show", "message"]);
  assert.deepEqual(q.find((it) => it.kind === "request").actions, ["allow", "deny"]);
  assert.equal(q.find((it) => it.kind === "request").expiresAt, T + 604000, "a request says when it lapses");
  assert.deepEqual(q.map((it) => it.key), ["gateway:gw_1", `session:${session(2).id}`, "actor:actor:wren", `session:${session(1).id}`, "request:req_1"]);
  assert.equal(new Set(q.map((it) => it.key)).size, q.length, "a key each");
  assert.equal(countOf(q), 5);
  assert.deepEqual(q.map(waitsWords), ["is asked for a gateway token", "needs permission", "asks", "asks", "asks to join XenoNet"]);
});

test("a window without the key: how many programs ask, never who, and nothing to press", () => {
  const q = needsYouQueue({ sessions: [session(1, "question", T)], actors: [actor("wren", "Wren", { kind: "permission", text: "May I?", since: T + 1 })], requests: [{ id: "req_1", name: "Heron", at: T }], canDecide: false, waiting: 3 });
  assert.deepEqual(q.map((it) => it.kind), ["question", "actor", "requests"], "undated after dated");
  const asks = q.at(-1);
  assert.deepEqual([asks.title, asks.count, asks.actions, waitsWords(asks)], ["3 programs", 3, [], "ask to join XenoNet"]);
  assert.ok(!JSON.stringify(q).includes("Heron"), "a request's name needs the key");
  assert.deepEqual(q[1].actions, ["show"], "writing to an actor is the window's");
  assert.equal(countOf(q), 5, "each program counts");
  assert.equal(waitsWords(needsYouQueue({ waiting: 1 })[0]), "asks to join XenoNet");
  assert.deepEqual(needsYouQueue({ waiting: 0 }), []);
});

test("another machine's waits: shown, never opened or dismissed from here, and a stale one last and uncounted", () => {
  const q = needsYouQueue({ sessions: [session(1, "question", T + 5000), session(2, "question", T, { host: "studio", stale: true }), session(3, "permission", T + 1000, { host: "studio" })] });
  assert.deepEqual(q.map((it) => [it.title, it.host ?? null]), [["Session 3", "studio"], ["Session 1", null], ["Session 2", "studio"]]);
  assert.deepEqual(q[0].actions, ["show"]);
  assert.equal(countOf(q), 2);
  // With the key, another machine's question can be answered from here.
  const keyed = needsYouQueue({ sessions: [session(1, "question", T, { host: "studio" })], canDecide: true });
  assert.deepEqual(keyed[0].actions, ["show", "reply"]);
});

test("ties keep their places, and odd input is left out rather than thrown on", () => {
  const a = { key: "session:a", since: T };
  const b = { key: "session:b", since: T };
  assert.deepEqual([b, a].sort(order), [a, b]);
  const q = needsYouQueue({ sessions: [null, { kind: "question" }, session(1, "question", "soon")], actors: [null, { id: "actor:x", needsYou: { kind: "odd" } }] });
  assert.deepEqual(q.map((it) => [it.kind, it.since]), [["actor", null], ["question", null]], "undated, by key");
  assert.equal(waitsWords(q[0]), "waits for you");
  assert.equal(q[0].text, "Waiting for you");
  assert.deepEqual(needsYouQueue(), []);
});

test("from /api/summary: its sessions, the actors that wait and how many programs ask, in the panel's order", () => {
  const summary = {
    needsYou: [session(1, "question", T + 2000), session(2, "permission", T + 4000, { host: "studio" })],
    actorsNeedYou: [{ id: "actor:wren", name: "Wren", kind: "question", text: "Ship tonight?", since: T + 3000 }],
    requests: 2,
  };
  const q = queueOfSummary(summary);
  assert.deepEqual(q.map((it) => [it.kind, it.title]), [["question", "Session 1"], ["actor", "Wren"], ["permission", "Session 2"], ["requests", "2 programs"]]);
  assert.deepEqual(q[1].actions, ["show"], "the summary has no key");
  assert.equal(countOf(q), 5);
  assert.deepEqual(queueOfSummary({ needsYou: [] }), [], "an older XenoNet's summary, without the rest");
  assert.deepEqual(queueOfSummary(null), []);
});

test("a run's permission prompt, from this machine or another, with Allow and Deny in the window alone; and a machine whose Claude Code needs a sign-in for XenoNet's runs", () => {
  const ask = { id: "ask_1", host: "tower", session: "claude:0190d3e0-0000-7000-8000-00000000000a", run: "run_1", title: "tower · Fix the login form wants to run Bash", tool: "Bash", input: "npm test", at: T - 30e3, until: T + 570e3 };
  const hint = { host: "tower", fix: "Claude Code on tower needs a sign-in for XenoNet's runs: run xenonet runs sign-in there", since: T - 60e3 };
  const q = needsYouQueue({ asks: [ask, { host: "x" }], hints: [hint, { fix: "no host" }], canDecide: true });
  assert.deepEqual(
    q.map((it) => [it.key, it.kind, it.actions]),
    [
      ["sign-in:tower", "sign-in", ["dismiss"]],
      ["ask:ask_1", "ask", ["allow", "deny"]],
    ],
  );
  assert.deepEqual([q[1].host, q[1].tool, q[1].text, q[1].run, q[1].expiresAt, q[1].warning], ["tower", "Bash", "npm test", "run_1", T + 570e3, null]);
  // One that may read the run's environment carries its machine's warning.
  const env = needsYouQueue({ asks: [{ ...ask, input: "printenv", warning: "This may read the run's environment" }], canDecide: true });
  assert.equal(env[0].warning, "This may read the run's environment");
  assert.deepEqual([q[0].title, q[0].text], ["Claude Code on tower", hint.fix]);
  // An ask from a marked session says so, and the queue keeps it (the driver leaves such an ask's words out).
  const guest = needsYouQueue({ asks: [{ ...ask, marked: true }], canDecide: true });
  assert.deepEqual([guest[0].marked, q[1].marked], [true, false]);
  assert.equal(waitsWords(q[1]), "wants to run a tool");
  assert.equal(waitsWords(q[0]), "needs a sign-in for XenoNet's runs");
  // Without the window's key the hint shows, and no ask: only the window answers one.
  assert.deepEqual(
    needsYouQueue({ asks: [ask], hints: [hint] }).map((it) => it.kind),
    ["sign-in"],
  );
  assert.equal(countOf(q), 2);
});

test("a project whose rule for its git identity and push account doesn't match: one item each, shown on the map, from the page or the summary", () => {
  const warn = { id: "project:atlas", title: "atlas", text: "Commits here don't use the git identity this project's rule names." };
  const q = needsYouQueue({ sessions: [session(1, "question", T)], identities: [warn, { id: "project:ledger", title: "ledger", text: null }, { title: "no id" }] });
  assert.deepEqual(q.map((it) => [it.kind, it.key]), [["question", `session:${session(1).id}`], ["identity", "identity:project:atlas"], ["identity", "identity:project:ledger"]], "undated after dated, by key");
  assert.deepEqual([q[1].title, q[1].text, q[1].actions, q[1].since], ["atlas", warn.text, ["show"], null]);
  assert.equal(waitsWords(q[1]), "would commit or push as the wrong identity");
  assert.equal(countOf(q), 3);
  assert.deepEqual(queueOfSummary({ identityWarnings: [warn] }).map((it) => it.key), ["identity:project:atlas"]);
  assert.deepEqual(queueOfSummary({ needsYou: [] }), [], "an older XenoNet's summary has none");
});

test("an A2A agent that wants you to sign in: its session to show and to tell, and its words as they are", () => {
  const wait = { id: "dlg_1", actor: "actor:scout", name: "Scout", session: session(1).id, text: "Sign in at https://scout.example.com/device", since: T - 1 };
  const q = needsYouQueue({ sessions: [session(1, "question", T)], a2a: [wait, { id: "dlg_2" }, null] });
  assert.deepEqual(q.map((it) => it.key), ["a2a:dlg_1", `session:${session(1).id}`]);
  assert.deepEqual([q[0].kind, q[0].id, q[0].title, q[0].actor, q[0].delegation, q[0].text, q[0].actions], ["a2a", wait.session, "Scout", "actor:scout", "dlg_1", wait.text, ["show", "message", "dismiss"]]);
  assert.equal(waitsWords(q[0]), "asks you to sign in");
  assert.equal(countOf(q), 2);
});
