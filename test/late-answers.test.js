// An answer that comes after you moved on: to another session's transcript,
// another search, or out of the replay; or that hasn't come yet.
import { test, afterEach, mock } from "node:test";
import assert from "node:assert/strict";
import { fakePage } from "./harness/fake-page.js";
import { createPreview } from "../src/preview.js";
import { createPalette } from "../src/palette.js";
import { createFilm } from "../src/film.js";
import { createReplay } from "../src/replay.js";

afterEach(() => mock.timers.reset());
const T = 1_800_000_000_000;
const session = (id) => ({ id, app: "claude", title: id, createdAt: T, updatedAt: T });
const says = (text, cursor = null) => ({ entries: [{ role: "user", ts: T, text }], cursor });

test("the transcript shown is the open session's, whichever answer comes last", async () => {
  const p = fakePage();
  const root = p.byId("preview");
  const preview = createPreview({ onOpenApp() {} });
  preview.open(session("claude:a"));
  const a = p.take("/api/session/claude%3Aa");
  preview.close();
  preview.open(session("claude:b"));
  const b = p.take("/api/session/claude%3Ab");
  await a.answer(says("from a", "a-older"));
  assert.doesNotMatch(root.querySelector(".p-list").innerHTML, /from a/);
  assert.equal(root.classList.contains("loading"), true, "b's is still loading");
  await b.answer(says("from b", "b-older"));
  assert.match(root.querySelector(".p-list").innerHTML, /from b/);
  p.wait(400);
  assert.equal(root.hidden, false, "the first one's close doesn't hide the second");
  void root.click("[data-earlier]");
  assert.match(p.take("/api/session/claude%3Ab").url, /cursor=b-older/);
  preview.close();
  p.wait(400);
  assert.equal(root.hidden, true);
});

test("a search that answers after the query changed, or the palette closed, leaves the list alone; a failed one says so", async () => {
  const p = fakePage();
  const root = p.byId("palette");
  const heard = [];
  const palette = createPalette({ sfx() {}, nodes: () => [], commands: () => [{ id: "replay", label: "Replay the last 24 hours", run() {} }], actions: () => [], onSearchResults: (r) => heard.push(r) });
  const input = root.querySelector("input");
  const list = root.querySelector(".pal-list");
  const type = async (q) => { input.value = q; void input.fire("input"); p.wait(300); await Promise.resolve(); };
  palette.open();
  await type("? retry");
  const search = p.take("/api/search");
  await type("replay");
  await search.answer({ results: [{ sessionId: "claude:a", title: "an old hit", hits: 1, app: "claude", snippets: [] }] });
  assert.match(list.innerHTML, /Replay the last/);
  assert.deepEqual(heard, []);

  await type("? retry");
  await p.take("/api/search").answer({ error: "XenoNet Service is restarting." }, 503);
  assert.match(list.innerHTML, /The search failed/);

  // Closed with a search about to start: it doesn't. Opened again before it
  // has faded out: it stays, and the key that opens it is right about it.
  input.value = "? late";
  void input.fire("input");
  palette.close();
  assert.equal(palette.isOpen, false);
  void p.page.fire("keydown", { key: "k", metaKey: true });
  p.wait(400);
  assert.deepEqual([palette.isOpen, root.hidden, p.requests.length], [true, false, 0]);
});

test("Enter runs nothing while a search has no answer, and the field's mark says whose the row it runs is", async () => {
  const p = fakePage();
  const root = p.byId("palette");
  const ran = [];
  const palette = createPalette({ sfx() {}, nodes: () => [], commands: () => [{ id: "pause-messages", label: "Pause messages", yours: true, run: () => ran.push("pause") }, { id: "paused", label: "Paused sessions", run: () => ran.push("list") }], actions: () => [] });
  const input = root.querySelector("input");
  let marked = null;
  input.toggleAttribute = (name, on) => { if (name === "data-yours-enter") marked = on; };
  const key = (k) => input.fire("keydown", { key: k });
  palette.open("pause");
  await Promise.resolve();
  assert.equal(marked, true);
  await key("ArrowDown");
  assert.equal(marked, false);
  // Typed over with a search: before it's asked, and before it's answered.
  input.value = "? retry";
  void input.fire("input");
  await key("Enter");
  assert.match(root.querySelector(".pal-list").innerHTML, /Searching…/);
  p.wait(300);
  await key("Enter");
  assert.deepEqual([ran, palette.isOpen, p.requests.length], [[], true, 1]);
  // Typed over with a command, the mark is right by the next key.
  input.value = "> pause";
  void input.fire("input");
  await Promise.resolve();
  assert.equal(marked, true);
  await key("Enter");
  assert.deepEqual(ran, ["pause"]);
});

test("a film whose replay can't read the day fails, and one stopped meanwhile just ends", async () => {
  const p = fakePage();
  const redactions = [];
  const scene = { nodes: () => [], reset() {}, setRedaction: (r) => redactions.push(r) };
  let entered = 0, answer;
  const replay = { active: false, cursor: 0, range: { start: 0, end: 1 }, enter: () => (entered++, new Promise((r) => (answer = r))), exit() {} };
  const film = createFilm({ scene, replay });
  const settle = async () => { for (let i = 0; i < 20; i++) await Promise.resolve(); };
  // Into the replay's own read of the day, past the title card.
  const start = async () => {
    const playing = film.play({ seconds: 7, reveal: { names: true } });
    await p.take("/api/constellation").answer({ date: "Friday, October 3", archetype: "pulsar", totals: { sessions: 1, turns: 1, toolCalls: 1, files: 0 }, tokens: 0, stars: [] });
    await p.take("/api/history").answer({ now: T, events: [{ ts: T - 1000, kind: "tool" }] });
    p.wait(3300);
    await settle();
    return { playing };
  };
  const failed = await start();
  assert.deepEqual([film.state, entered], ["playing", 1]);
  answer();
  await assert.rejects(failed.playing, /couldn't read the last 24 hours/);
  assert.deepEqual([film.state, redactions.at(-1)], ["idle", null], "and the map is as it was");

  const stopped = await start();
  film.stop();
  answer();
  await stopped.playing;
  assert.equal(film.state, "idle");
});

test("the replay asked for twice plays once, and leaving while it loads cancels it", async () => {
  const p = fakePage();
  const clock = [];
  const toasts = [];
  const scene = { nodes: () => [], actors: () => [], setVisible() {}, actorLayer: { setClock() {} }, activity() {}, actorEvent() {} };
  const replay = createReplay({ scene, hud: { setClock: (c) => clock.push(c), activity() {}, toast: (m, bad) => toasts.push([m, bad]) }, sfx() {}, getCanvas() {} });
  const history = { now: T, events: [{ ts: T - 1000, kind: "tool" }] };
  const answer = async () => { await p.take("/api/history").answer(history); await p.take("/api/actors/events")?.answer({ events: [] }); };

  void replay.enter();
  void replay.enter();
  await answer();
  assert.equal(replay.active, false, "the first was overtaken");
  await answer();
  assert.equal(replay.active, true);
  p.frames(16);
  replay.exit();
  assert.equal(p.waitingFrames(), 0, "nothing of it goes on");
  assert.equal(clock.at(-1), null);

  void replay.enter();
  replay.exit();
  await answer();
  assert.equal(replay.active, false);

  void replay.enter();
  await p.take("/api/history").fail();
  void replay.enter();
  await p.take("/api/history").answer({ now: T, events: [] });
  assert.deepEqual(toasts, [["Couldn't read the last 24 hours", true], ["Nothing to replay yet", undefined]]);
  void replay.enter();
  await answer();
  assert.equal(replay.active, true, "and it can be asked for again");
  replay.exit();
});
