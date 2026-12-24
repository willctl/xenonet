import assert from "node:assert/strict";
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { after, test } from "node:test";
import type { Act } from "../acts.ts";
import { type Driver, type Program, type Turn, claudeCode, fake } from "../drivers.ts";
import { ActFailed, type Context, Denied, type FailureKind, type Grant, HarnessFailure, OverBudget, WaitTimeout, t } from "../index.ts";
import { type RunOptions, run, send } from "../host.ts";

const wide: Grant = { harnesses: ["fake"], tokens: 1_000_000, minutes: 5, acts: ["note"], edits: true };
// Every test's folders in one, which goes when they are done.
const root = mkdtempSync(join(tmpdir(), "xeno-test-"));
after(() => rmSync(root, { recursive: true, force: true, maxRetries: 5 }));
const folder = () => mkdtempSync(join(root, "t-"));
const go = (body: (x: Context, input: any) => unknown, more: Partial<RunOptions> & { grant?: Partial<Grant>; answer?: (t: Turn) => unknown; cost?: number } = {}) =>
  run({
    dir: folder(), source: "v1", acts: { note: (v) => v },
    drivers: { fake: fake(more.answer ?? ((t) => `re: ${t.prompt}`), more.cost) },
    script: { meta: { name: "test", grant: { ...wide, ...more.grant } }, default: body },
    ...more,
  });
const lines = (dir: string) => readFileSync(join(dir, "journal.jsonl"), "utf8").trimEnd().split("\n");
const later = (ms: number) => new Promise((r) => setTimeout(r, ms));

// Follow-up asks, plain Promise.all with sessions opened after an await, scoped branches, a caught
// failure, an act and the clock: everything whose order could go wrong on a resume.
const busy = async (x: Context) => {
  const first = x.open("fake");
  const a = await first.ask("a");
  const plain = await Promise.all([1, 2, 3].map(async (i) => {
    const one = await x.open("fake").ask(`one ${i}`);
    return x.open("fake").ask(`two after ${one}`);
  }));
  const scoped = await x.all(["p", "q"], async (n) => {
    await later(n === "p" ? 5 : 0);
    const s = x.open("fake");
    return [await s.ask(n), await s.ask(`${n} again`)];
  });
  const caught = await x.open("fake").ask("fail").catch((e) => (e instanceof HarnessFailure ? e.kind : "other class"));
  const noted = await x.act("note", { a, at: x.now(), dice: x.random() }, { key: "note-1" });
  return { a, plain, scoped, caught, noted, last: await first.ask("last") };
};
const uneven = (count: { n: number }) => async (t: Turn) => {
  count.n++;
  await later(Math.random() * 8);
  if (t.prompt === "fail") throw new HarnessFailure("rate_limited", "slow down");
  return `re: ${t.prompt}`;
};

test("a finished run replays without a call, and gives the same value", async () => {
  const dir = folder(), count = { n: 0 };
  const one = await go(busy, { dir, answer: uneven(count) });
  assert.ok(one.ok, String(one.error));
  assert.equal(count.n, 13);
  const two = await go(busy, { dir, answer: uneven(count) });
  assert.deepEqual([two.ok, two.value, count.n, two.stats.live, two.stats.replayed], [true, one.value, 13, 0, 13]);
});

test("a run cut off at any line of its journal finishes the same, paying only for what's missing", async () => {
  for (let round = 0; round < 3; round++) {
    const dir = folder(), count = { n: 0 };
    const whole = await go(busy, { dir, answer: uneven(count) });
    const all = lines(dir);
    const strip = (v: any) => ({ ...v, noted: 0 });
    for (let k = 1; k < all.length; k++) {
      const cut = folder(), again = { n: 0 };
      // Half of the next line too, as a crash in the middle of a write leaves it.
      writeFileSync(join(cut, "journal.jsonl"), all.slice(0, k).join("\n") + "\n" + all[k].slice(0, 9));
      const had = all.slice(0, k).filter((l) => l.includes('"t":"end"') && l.includes('"usage"')).length;
      const r = await go(busy, { dir: cut, answer: uneven(again) });
      assert.ok(r.ok, `cut at ${k}: ${r.error}`);
      assert.deepEqual(strip(r.value), strip(whole.value));
      assert.equal(again.n, 13 - had, `cut at ${k}`);
      const third = await go(busy, { dir: cut, answer: uneven(again) });
      assert.deepEqual([third.ok, third.value, third.stats.live], [true, r.value, 0]);
    }
  }
});

test("a changed call is named, and the script can't swallow it", async () => {
  const dir = folder();
  let word = "before";
  const body = async (x: Context) => { await x.open("fake").ask("same"); return x.open("fake").ask(word).catch(() => "swallowed"); };
  await go(body, { dir });
  word = "after";
  const r = await go(body, { dir });
  assert.equal(r.error?.name, "Diverged");
  assert.match(r.error!.message, /fake#2\/ask#1.*"fake: before".*"fake: after"/);
  assert.equal((await go(async () => 1, { dir })).error?.name, "Diverged", "calls never made");
  await assert.rejects(go(body, { dir, source: "v2" }), /script changed/);
  await assert.rejects(go(body, { dir, input: 5 }), /input/);
});

test("a cut-off act runs again only with its key, or when a person says so", async () => {
  for (const key of ["k1", undefined]) {
    const dir = folder(), seen: unknown[] = [];
    const acts: Record<string, Act> = { note: (v, how) => { seen.push(how.key); return v; } };
    const body = (x: Context) => x.act("note", 1, { key });
    await go(body, { dir, acts });
    writeFileSync(join(dir, "journal.jsonl"), lines(dir).filter((l) => !/"t":"(end|done)"/.test(l)).join("\n") + "\n");
    const r = await go(body, { dir, acts });
    assert.deepEqual([r.ok, r.error?.name, seen], key ? [true, undefined, ["k1", "k1"]] : [false, "Ambiguous", [undefined]]);
    if (!key) assert.ok((await go(body, { dir, acts, redo: ["act note#1"] })).ok);
  }
});

test("a failed run tries the call it died of again", async () => {
  const dir = folder();
  let calls = 0, down = true;
  const answer = () => { calls++; if (down && calls === 2) throw new HarnessFailure("rate_limited", "wait"); return "ok"; };
  const body = async (x: Context) => { const s = x.open("fake"); await s.ask("1"); return s.ask("2"); };
  assert.equal((await go(body, { dir, answer })).ok, false);
  down = false;
  assert.deepEqual([(await go(body, { dir, answer })).value, calls], ["ok", 3]);
});

test("a child never has more than its parent", async () => {
  await go(async (x) => {
    for (const bad of [{ harnesses: ["codex"] }, { acts: ["exec"] }]) assert.throws(() => x.narrow(bad), Denied);
    for (const bad of [{ tokens: 2_000_000 }, { tokens: -1 }, { tokens: NaN }, { minutes: 6 }, { minutes: NaN }]) assert.throws(() => x.narrow(bad), OverBudget);
    const child = x.narrow({ acts: [], edits: false, tokens: 10_000 });
    assert.throws(() => child.narrow({ acts: ["note"] }), Denied);
    assert.throws(() => child.narrow({ tokens: 10_001 }), OverBudget);
    assert.throws(() => child.open("fake", { cwd: "/", grant: { edits: true } }), Denied);
    await assert.rejects(child.act("note", 1), Denied);
    // Both children are held from the parent at once, however little either has used.
    x.narrow({ tokens: 990_000 });
    assert.throws(() => x.narrow({ tokens: 1 }), OverBudget);
    child.close();
    x.narrow({ tokens: 10_000 });
  }).then((r) => assert.ok(r.ok, String(r.error)));
});

test("a script that changes its own grant gains nothing", async () => {
  const meta = { name: "test", grant: { ...wide, acts: [] as string[] } };
  const r = await go(() => {}, { script: { meta, default: async (x: Context) => { meta.grant.acts.push("note"); return x.act("note", 1); } } });
  assert.equal(r.error?.name, "Denied");
});

test("edits only where the session asks for them", async () => {
  const tools: string[] = [];
  await go(async (x) => {
    await x.open("fake").ask("1");
    await x.open("fake", { cwd: "/tmp" }).ask("2");
    await x.open("fake", { cwd: "/tmp", grant: { edits: true } }).ask("3");
  }, { answer: (t) => { tools.push(t.tools); return ""; } });
  assert.deepEqual(tools, ["none", "read", "edit"]);
});

test("a budget holds with calls side by side", async () => {
  let calls = 0;
  const body = (x: Context) => x.all([1, 2, 3, 4, 5, 6, 7, 8], (i) => x.open("fake").ask(`${i}`, { reserve: 1000 }));
  const r = await go(body, { cost: 1000, grant: { tokens: 3500 }, answer: () => { calls++; return ""; } });
  assert.deepEqual([r.error?.name, calls], ["OverBudget", 3]);
  // Settling for less than was set aside lets the ones waiting in: 8 x 100 fits in 2000.
  assert.ok((await go(body, { cost: 100, grant: { tokens: 2000 } })).ok);
});

test("a turn that runs past the grant is stopped while it runs", async () => {
  const greedy: Driver = {
    probe: async () => ({ ok: true, version: "1" }),
    async *run() { for (let n = 1; ; n++) { await later(1); yield { type: "usage", usage: { input: n * 100, output: 0, cached: 0 } }; } },
  };
  const r = await go((x) => x.open("fake").ask("go", { reserve: 500 }), { drivers: { fake: greedy }, grant: { tokens: 1000 } });
  assert.deepEqual([r.error?.name, r.stats.used.input], ["OverBudget", 1100]);
});

test("a wrong answer gets one repair, then fails as bad_output", async () => {
  const returns = t.object({ n: t.number(), tag: t.optional(t.enum(["a", "b"])) });
  const answers: any[] = [{ n: "1" }, { n: 1, tag: "a" }];
  const prompts: string[] = [];
  const good = await go((x) => x.open("fake").ask("q", { returns }), { answer: (t) => { prompts.push(t.prompt); return answers.shift(); } });
  assert.deepEqual(good.value, { n: 1, tag: "a" });
  assert.match(prompts[1], /\$\.n: expected number, got string/);
  const bad = await go((x) => x.open("fake").ask("q", { returns }), { answer: () => ({ n: 1, tag: "c", more: 1 }) });
  assert.deepEqual([(bad.error as HarnessFailure).kind, bad.stats.used.input], ["bad_output", 200]);
});

test("each kind of failure reaches the script by its kind", async () => {
  for (const kind of ["signed_out", "rate_limited", "not_installed", "crashed"] as FailureKind[]) {
    const r = await go((x) => x.open("fake").ask("q"), { answer: () => { throw new HarnessFailure(kind, "no"); } });
    assert.ok(r.error instanceof HarnessFailure && r.error.kind === kind);
  }
  const slow = await go((x) => x.open("fake").ask("q", { timeout: 0.02 }), { answer: () => new Promise(() => {}) });
  assert.equal((slow.error as HarnessFailure).kind, "timed_out");
  const act = await go((x) => x.act("note", 1), { acts: { note: () => { throw new Error("disk full"); } } });
  assert.ok(act.error instanceof ActFailed);
});

// Programs that stand in for `claude`, for what its driver makes of an exit: Node scripts, since
// Windows starts no shell script.
test("the claude-code driver names how a program failed", async () => {
  const says = (body: string): Program => { const p = join(folder(), "claude.mjs"); writeFileSync(p, `for await (const _ of process.stdin);\n${body}\n`); return [process.execPath, p]; };
  const result = (fields: object) => `console.log(${JSON.stringify(JSON.stringify({ type: "result", subtype: "success", session_id: "s", usage: { input_tokens: 1, output_tokens: 2 }, ...fields }))});`;
  const cases: [Program, FailureKind, number?][] = [
    ["/no/such/claude", "not_installed"],
    [says(`console.error("Please run /login"); process.exitCode = 1;`), "signed_out"],
    [says(result({ is_error: true, result: "You hit your usage limit" })), "rate_limited"],
    [says(result({ is_error: true, subtype: "error_max_structured_output_retries" })), "bad_output"],
    [says("setTimeout(() => {}, 30_000);"), "timed_out", 1],
    [says(`process.stdout.write('{"type":"sys'); process.exitCode = 3;`), "crashed"],
  ];
  for (const [program, kind, timeout = 20] of cases) {
    const r = await go((x) => x.open("fake").ask("q", { timeout }), { drivers: { fake: claudeCode(program) } });
    assert.equal((r.error as HarnessFailure).kind, kind, `${kind}: ${r.error?.message}`);
  }
  assert.equal((await go((x) => x.open("fake").ask("q"), { drivers: { fake: claudeCode(says(result({ result: "hi" }))) } })).value, "hi");
});

test("a wait takes the next event of its name, and replays it", async () => {
  const dir = folder();
  const body = async (x: Context) => [await x.wait("go"), await x.wait("go", { timeout: 5 }), await x.wait("never", { timeout: 0.05 }).catch((e) => e instanceof WaitTimeout)];
  setTimeout(() => { send(dir, "go", 1); send(dir, "other", 0); send(dir, "go", 2); }, 30);
  assert.deepEqual((await go(body, { dir })).value, [1, 2, true]);
  send(dir, "never", 1);
  assert.deepEqual((await go(body, { dir })).value, [1, 2, true]);
});

test("a grant without a limit is refused, not taken as no limit", async () => {
  await assert.rejects(go(() => 1, { grant: { minutes: undefined } }), /minutes/);
  await assert.rejects(go(() => 1, { grant: { tokens: NaN } }), /tokens/);
  assert.equal((await go((x) => x.act("note", 1), { grant: { acts: undefined } })).error?.name, "Denied");
});
