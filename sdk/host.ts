import { AsyncLocalStorage } from "node:async_hooks";
import { appendFileSync, existsSync, mkdirSync, readFileSync } from "node:fs";
import { join, resolve } from "node:path";
import type { Act } from "./acts.ts";
import { Budget } from "./budget.ts";
import type { Driver, Event, Turn } from "./drivers.ts";
import { ActFailed, Ambiguous, Denied, Diverged, HarnessFailure, OverBudget, WaitTimeout, XenoError, revive, save } from "./errors.ts";
import { type Begin, type End, Journal, type Usage, hash, tokens } from "./journal.ts";
import { type Schema, faults } from "./schema.ts";

export type Grant = {
  harnesses: string[];
  /** Input and output tokens, cache reads left out. */
  tokens: number;
  minutes: number;
  acts?: string[];
  /** Whether a session may be opened with `grant: { edits: true }`. */
  edits?: boolean;
};
export type Meta = { name: string; grant: Grant };

export type OpenOptions = {
  model?: string;
  /** The folder the session may read. Without one it has no file tools at all. */
  cwd?: string;
  /** The system prompt. */
  instructions?: string;
  /** Narrows this session. A session only edits files with `edits: true` here. */
  grant?: Partial<Grant>;
};
export type AskOptions = {
  /** Tokens set aside before the turn starts (default 5000); it settles for what it used. */
  reserve?: number;
  /** Seconds before the turn is stopped as `timed_out` (default 600). */
  timeout?: number;
};
export interface Session {
  ask(prompt: string, options?: AskOptions): Promise<string>;
  ask<T>(prompt: string, options: AskOptions & { returns: Schema<T> }): Promise<T>;
}
export interface Context {
  open(harness: string, options?: OpenOptions): Session;
  act<T = any>(name: string, input: unknown, options?: { key?: string }): Promise<T>;
  all<T extends readonly unknown[]>(promises: readonly [...T]): Promise<{ -readonly [K in keyof T]: Awaited<T[K]> }>;
  all<I, R>(items: readonly I[], each: (item: I, index: number) => Promise<R>): Promise<R[]>;
  wait<T = any>(event: string, options?: { timeout?: number; returns?: Schema<T> }): Promise<T>;
  narrow(grant: Partial<Grant>): Context & { close(): void };
  now(): number;
  random(): number;
}
export type Script = { meta: Meta; default: (x: Context, input: any) => unknown };

export type Outcome = {
  ok: boolean;
  value?: unknown;
  error?: Error;
  /** Asks this attempt sent to a harness, and those the journal answered. */
  stats: { live: number; replayed: number; used: Usage; saved: Usage; ms: number };
};
export type RunOptions = {
  dir: string;
  script: Script;
  /** The hash of the script's source, which the run is pinned to. */
  source: string;
  input?: unknown;
  drivers: Record<string, Driver>;
  acts: Record<string, Act>;
  progress?: (line: string) => void;
  /** Acts that were cut off, by journal key, which a person has said to run again. */
  redo?: string[];
  /** Asks that may run at once. */
  width?: number;
};

type Limits = { grant: Grant; budget: Budget; until: number };
type Scope = { path: string; counts: Map<string, number> };
type Live = { value?: unknown; usage?: Usage; thread?: string };
type Call = {
  kind: Begin["kind"]; key: string; label: string; request: unknown; limits: Limits; reserve?: number; act_key?: string;
  live: (begun: Begin, spend: (u: Usage) => void) => Promise<Live>;
};

const DEFAULT_RESERVE = 5000;
const zero = (): Usage => ({ input: 0, output: 0, cached: 0 });
const add = (a: Usage, b?: Usage): void => { if (b) { a.input += b.input; a.output += b.output; a.cached += b.cached; } };
const clip = (s: string, n = 70): string => { const one = s.replace(/\s+/g, " ").trim(); return one.length > n ? one.slice(0, n - 1) + "…" : one; };

export const eventsFile = (dir: string): string => join(dir, "events.jsonl");
/** Delivers an event to a run's `wait`, from any process. */
export function send(dir: string, name: string, value: unknown): void {
  mkdirSync(dir, { recursive: true });
  appendFileSync(eventsFile(dir), JSON.stringify({ name, value }) + "\n");
}

// A child asks for less than its parent has, or is refused. What it leaves out it shares.
function narrowed(of: Limits, want: Partial<Grant>, now: number): Limits {
  const g = of.grant;
  for (const k of ["harnesses", "acts"] as const) {
    const extra = (want[k] ?? []).filter((v) => !g[k]?.includes(v));
    if (extra.length) throw new Denied(`the grant has no ${k} ${extra.join(", ")}`);
  }
  if (want.edits && !g.edits) throw new Denied("the grant doesn't allow edits");
  if (want.minutes !== undefined && !(want.minutes <= g.minutes)) throw new OverBudget(`asked for ${want.minutes} minutes of ${g.minutes}`);
  return {
    grant: { harnesses: want.harnesses ?? g.harnesses, acts: want.acts ?? g.acts, edits: want.edits ?? g.edits, tokens: want.tokens ?? g.tokens, minutes: want.minutes ?? g.minutes },
    budget: want.tokens === undefined ? of.budget : new Budget(want.tokens, of.budget),
    until: want.minutes === undefined ? of.until : Math.min(of.until, now + want.minutes * 60_000),
  };
}

/** Runs a script, or goes on with a run that has a journal. Every check of the grant is here, on
 * the host's own objects: the script only ever holds closures. */
export async function run(o: RunOptions): Promise<Outcome> {
  const grant = structuredClone(o.script.meta.grant);
  // A missing number would compare as no limit at all.
  for (const k of ["tokens", "minutes"] as const) if (!(grant?.[k] > 0)) throw new Denied(`meta.grant needs a number of ${k}`);
  if (!Array.isArray(grant.harnesses)) throw new Denied("meta.grant needs its harnesses");
  const journal = new Journal(join(o.dir, "journal.jsonl"));
  const started = Date.now();
  const say = o.progress ?? (() => {});
  const stats = { live: 0, replayed: 0, used: zero(), saved: zero(), ms: 0 };
  const stop = new AbortController();
  let over = false;
  // An error the script may not swallow: the run's record and its script no longer agree.
  let fatal: XenoError | undefined;
  const die = (e: XenoError): XenoError => (fatal ??= e);

  // ── What the journal already has ────────────────────────────────────────────
  const first = journal.lines[0];
  if (first?.t === "run") {
    if (first.hash !== o.source) throw new Diverged(`the script changed since this run started (${first.hash} then, ${o.source} now); start a new run`);
    if (o.input !== undefined && hash(o.input) !== hash(first.input)) throw new Diverged("the input isn't the one this run started with");
  } else journal.add({ t: "run", script: o.script.meta.name, hash: o.source, input: o.input ?? null, meta: o.script.meta, at: started });
  const input = structuredClone((journal.lines[0] as { input: unknown }).input);

  const begun = new Map<string, Begin>();
  const ended = new Map<string, End>();
  const opened = new Map<string, { hash: string; label: string }>();
  const values = new Map<string, number>();
  let before = 0; // Milliseconds the earlier attempts ran.
  let since = 0;
  for (const l of journal.lines) {
    if (l.t === "begin") begun.set(l.key, l);
    if (l.t === "end") { ended.delete(l.key); ended.set(l.key, l); }
    if (l.t === "open") opened.set(l.key, l);
    if (l.t === "value") values.set(l.key, l.value);
    if (l.t === "attempt") since = l.at;
    // The call a failed run died of is tried again; a failure the script caught is replayed. An act
    // without a key stays failed, since trying it twice could do it twice.
    if (l.t === "done" && l.cause && !(begun.get(l.cause)?.kind === "act" && !begun.get(l.cause)?.act_key)) ended.delete(l.cause);
    if ("at" in l && since) { before += l.at - since; since = l.at; }
  }
  journal.add({ t: "attempt", pid: process.pid, at: started });
  const active = (): number => before + Date.now() - started;

  // ── Keys ────────────────────────────────────────────────────────────────────
  // A key is where a call is: its session or its branch of `x.all(items, each)`, and its number
  // there. The request's hash is checked against the key, so a changed call has a name.
  const scopes = new AsyncLocalStorage<Scope>();
  const root: Scope = { path: "", counts: new Map() };
  const count = (counts: Map<string, number>, what: string): number => { const n = (counts.get(what) ?? 0) + 1; counts.set(what, n); return n; };
  const keyOf = (what: string): string => { const s = scopes.getStore() ?? root; return `${s.path}${what}#${count(s.counts, what)}`; };
  const recorded = (what: string, make: () => number): number => {
    if (fatal) throw fatal;
    const key = keyOf(what);
    if (!values.has(key)) { const value = make(); values.set(key, value); journal.add({ t: "value", key, value }); }
    return values.get(key)!;
  };

  // ── Delivery ────────────────────────────────────────────────────────────────
  // Results reach the script one at a time, in the order the journal has them, and each gets to run
  // the script on before the next. So a resumed run interleaves as the first did, and calls made
  // after a plain Promise.all's branches get the same numbers again.
  const order = [...ended.keys()];
  const ready = new Map<string, () => void>();
  let pumping = false;
  let patience: NodeJS.Timeout | undefined;
  const pump = async (): Promise<void> => {
    if (pumping) return;
    pumping = true;
    clearTimeout(patience);
    while (order.length && ready.has(order[0])) {
      const key = order.shift()!;
      ready.get(key)!();
      ready.delete(key);
      await new Promise((r) => setImmediate(r));
    }
    pumping = false;
    if (!ready.size) return;
    // The next in order wasn't asked for. The script may be busy with work of its own, or the call
    // may never come; either way the ones waiting must not wait for ever.
    patience = setTimeout(() => {
      const next = order.findIndex((k) => ready.has(k));
      if (next > 0) order.unshift(...order.splice(next, 1));
      void pump();
    }, 500);
  };
  const turnOf = (key: string): Promise<void> => new Promise((r) => { ready.set(key, r); void pump(); });

  let running = 0;
  const queue: (() => void)[] = [];
  const width = o.width ?? 4;

  async function call(c: Call): Promise<Live> {
    if (fatal) throw fatal;
    const h = hash(c.request);
    const was = begun.get(c.key);
    if (was && was.hash !== h) throw die(new Diverged(`${c.key} isn't the call the journal has: it was "${was.label}", and is now "${c.label}"`));
    const budget = c.kind === "ask" ? c.limits.budget : undefined;
    let held = false;
    let end = ended.get(c.key);
    const replay = !!end;
    let refusal: unknown;
    try {
      if (!replay && active() > c.limits.until) throw new OverBudget("the grant's minutes are used up");
      if (budget) { await budget.hold(c.reserve!); held = true; }
    } catch (e) { refusal = e; }

    if (!end) {
      if (was && !refusal) {
        if (c.kind === "act" && !c.act_key && !o.redo?.includes(c.key)) {
          throw die(new Ambiguous(`${c.key} (${c.label}) was cut off and has no key, so it may or may not have happened. Check, then resume with --redo "${c.key}" to run it again`));
        }
        say(`? ${c.key} was cut off; running it again${c.act_key ? ` with key ${c.act_key}` : ""}`);
      }
      const slot = c.kind === "ask" && !refusal;
      if (slot) { while (running >= width) await new Promise<void>((r) => queue.push(r)); running++; }
      const from = Date.now();
      const begin: Begin = was ?? { t: "begin", key: c.key, kind: c.kind, hash: h, label: c.label, at: from, ...(c.act_key && { act_key: c.act_key }) };
      if (!was) { begun.set(c.key, begin); journal.add(begin); }
      const usage = zero();
      let ok = true, out: Live = {}, error: unknown;
      try {
        if (refusal) throw refusal;
        say(`→ ${c.key} ${c.label}`);
        out = await c.live(begin, (u) => add(usage, u));
      } catch (e) { ok = false; error = e; }
      if (slot) { running--; queue.shift()?.(); }
      // The run is over (another branch failed): leave the call open, for a resume to run again.
      if (over) throw error ?? new XenoError("the run is over");
      const at = Date.now();
      end = { t: "end", key: c.key, ok, value: out.value, thread: out.thread, at, ms: at - from, ...(c.kind === "ask" && { usage }), ...(!ok && { error: save(error) }) };
      journal.add(end);
      order.push(c.key);
      if (c.kind === "ask" && !refusal) { stats.live++; add(stats.used, usage); }
      say(`${ok ? "✓" : "✗"} ${c.key} ${c.kind === "ask" ? `${tokens(usage)} tokens, ` : ""}${((at - from) / 1000).toFixed(1)}s${ok ? "" : `  ${clip(String((error as Error).message))}`}`);
    } else if (c.kind === "ask") { stats.replayed++; add(stats.saved, end.usage); }

    await turnOf(c.key);
    if (replay) say(`= ${c.key} from the journal`);
    if (held) budget!.settle(c.reserve!, end.usage ? tokens(end.usage) : 0);
    if (!end.ok) throw revive(end.error!, c.key);
    // A copy, so a script that changes a result doesn't change the journal's.
    return { value: structuredClone(end.value), thread: end.thread };
  }

  // One turn, with the grant watching it. Races the driver, which may not honour the signal.
  async function turn(driver: Driver, t: Omit<Turn, "signal">, limits: Limits, reserve: number, timeout: number, spent: Usage): Promise<Extract<Event, { type: "ended" }>> {
    const cut = new AbortController();
    let why: XenoError | undefined;
    const end = (e: XenoError) => { why ??= e; cut.abort(); };
    const left = limits.until - active();
    const timer = setTimeout(() => end(left < timeout * 1000 ? new OverBudget("the grant's minutes ran out during the turn") : new HarnessFailure("timed_out", `no answer within ${timeout}s`)), Math.max(0, Math.min(left, timeout * 1000)));
    const quit = () => end(new XenoError("the run is over"));
    stop.signal.addEventListener("abort", quit);
    const aborted = new Promise<never>((_, no) => cut.signal.addEventListener("abort", () => no(why)));
    aborted.catch(() => {});
    const events = driver.run({ ...t, signal: cut.signal })[Symbol.asyncIterator]();
    let last = zero();
    let settled = false;
    try {
      for (;;) {
        const { done, value: e } = await Promise.race([events.next(), aborted]);
        if (done) throw new HarnessFailure("crashed", "the driver ended without saying how");
        if (e.type === "tool") say(`  · ${e.name}`);
        if (e.type === "usage") {
          last = e.usage;
          if (tokens(spent) + tokens(last) > reserve + limits.budget.free) end(new OverBudget(`the turn ran past the grant at ${tokens(spent) + tokens(last)} tokens`));
        }
        if (e.type === "ended") { add(spent, e.usage); settled = true; return e; }
      }
    } finally {
      if (!settled) add(spent, last);
      clearTimeout(timer);
      stop.signal.removeEventListener("abort", quit);
      void events.return?.().catch(() => {});
    }
  }

  function open(limits: Limits, harness: string, opts: OpenOptions = {}): Session {
    if (fatal) throw fatal;
    if (!limits.grant.harnesses.includes(harness)) throw new Denied(`the grant doesn't allow the harness ${harness}`);
    const driver = o.drivers[harness];
    if (!driver) throw new Denied(`this host has no harness ${harness}`);
    const mine = opts.grant ? narrowed(limits, opts.grant, opts.grant.minutes === undefined ? 0 : recorded("minutes", active)) : limits;
    const tools = opts.grant?.edits ? "edit" : opts.cwd ? "read" : "none";
    if (tools === "edit" && !opts.cwd) throw new Denied("a session that edits needs a cwd");
    const id = keyOf(harness);
    const about = { harness, model: opts.model, cwd: opts.cwd, instructions: opts.instructions, tools };
    const h = hash(about);
    const label = `${harness} ${opts.model ?? "default model"} ${tools}`;
    const was = opened.get(id);
    if (was && was.hash !== h) throw die(new Diverged(`${id} isn't the session the journal has: it was "${was.label}", and is now "${label}"`));
    if (!was) { opened.set(id, { hash: h, label }); journal.add({ t: "open", key: id, hash: h, label }); }
    let asked = 0;
    let thread: string | undefined;
    // A session is one conversation, so its asks go one after another.
    let last: Promise<unknown> = Promise.resolve();
    const ask = (prompt: string, a: AskOptions & { returns?: Schema<unknown> } = {}): Promise<any> => {
      const key = `${id}/ask#${++asked}`;
      const reserve = a.reserve ?? DEFAULT_RESERVE;
      const next = last.then(() => call({
        kind: "ask", key, limits: mine, reserve, label: `${opts.model ?? harness}: ${clip(prompt)}`,
        request: { ...about, prompt, schema: a.returns?.json },
        live: async (_, spend) => {
          const work = join(o.dir, "empty");
          mkdirSync(work, { recursive: true });
          const spent = zero();
          let say_ = prompt;
          let from = thread;
          try {
            for (let tries = 1; ; tries++) {
              const e = await turn(driver, { prompt: say_, model: opts.model, instructions: opts.instructions, cwd: opts.cwd ? resolve(opts.cwd) : work, tools, schema: a.returns?.json, thread: from }, mine, reserve, a.timeout ?? 600, spent);
              if (!e.ok && e.kind !== "bad_output") throw new HarnessFailure(e.kind, e.message);
              if (e.ok && !a.returns) return { value: e.text, thread: e.thread };
              let value = e.ok ? e.value : undefined;
              if (e.ok && value === undefined) try { value = JSON.parse(e.text); } catch { /* wrong either way */ }
              const wrong = e.ok ? faults(a.returns!.json, value) : [e.message];
              if (!wrong.length) return { value, thread: e.thread };
              if (tries === 2) throw new HarnessFailure("bad_output", `the answer doesn't match the schema: ${wrong.join("; ")}`);
              say(`! ${key} doesn't match its schema; asking once more`);
              say_ = `Your last answer didn't match the schema:\n${wrong.join("\n")}\n\nAnswer again. The request was:\n${prompt}`;
              from = e.thread ?? from;
            }
          } finally { spend(spent); }
        },
      })).then((r) => { thread = r.thread ?? thread; return r.value; });
      last = next.catch(() => {});
      return next;
    };
    return { ask };
  }

  const waits = new Map<string, number>();
  function context(limits: Limits, close?: () => void): Context & { close(): void } {
    return {
      open: (harness, opts) => open(limits, harness, opts),
      act: async (name, value, how = {}) => {
        if (!limits.grant.acts?.includes(name)) throw new Denied(`the grant doesn't allow the act ${name}`);
        const act = Object.hasOwn(o.acts, name) ? o.acts[name] : undefined;
        if (!act) throw new Denied(`this host has no act ${name}`);
        const r = await call({
          kind: "act", key: keyOf(`act ${name}`), label: clip(`${name} ${JSON.stringify(value)}`), limits, request: { name, value, key: how.key }, act_key: how.key,
          live: async () => {
            try { return { value: await act(structuredClone(value), { key: how.key, signal: stop.signal }) }; } catch (e) { throw new ActFailed(`${name}: ${(e as Error).message}`); }
          },
        });
        return r.value as any;
      },
      // Waits for every branch before it throws, so none is left running behind a caught error.
      all: async (items: readonly any[], each?: (item: any, i: number) => Promise<any>) => {
        const at = each && keyOf("all");
        const branch = (item: unknown, i: number) => scopes.run({ path: `${at}[${i}]/`, counts: new Map() }, async () => each!(item, i));
        const results = await Promise.allSettled(each ? items.map(branch) : items);
        const bad = results.find((r) => r.status === "rejected");
        if (bad) throw bad.reason;
        return results.map((r) => (r as PromiseFulfilledResult<any>).value) as any;
      },
      wait: async (name, how = {}) => {
        const nth = count(waits, name);
        const r = await call({
          kind: "wait", key: keyOf(`wait ${name}`), label: `${name} (event ${nth})`, limits, request: { name, nth, timeout: how.timeout, schema: how.returns?.json },
          live: async (begin) => {
            // From when it first began, so a resume doesn't start the timeout again.
            const until = how.timeout === undefined ? Infinity : begin.at + how.timeout * 1000;
            for (;;) {
              const sent = existsSync(eventsFile(o.dir)) ? readFileSync(eventsFile(o.dir), "utf8").split("\n").slice(0, -1).map((l) => JSON.parse(l)).filter((e) => e.name === name) : [];
              if (sent.length >= nth) {
                const { value } = sent[nth - 1];
                const wrong = how.returns ? faults(how.returns.json, value) : [];
                if (wrong.length) throw new XenoError(`the event ${name} doesn't match its schema: ${wrong.join("; ")}`);
                return { value };
              }
              if (Date.now() >= until) throw new WaitTimeout(`no ${name} within ${how.timeout}s`);
              if (active() > limits.until) throw new OverBudget("the grant's minutes ran out during the wait");
              if (over) throw new XenoError("the run is over");
              await new Promise((r) => setTimeout(r, 50));
            }
          },
        });
        return r.value as any;
      },
      narrow: (want) => {
        const child = narrowed(limits, want, want.minutes === undefined ? 0 : recorded("minutes", active));
        return context(child, want.tokens === undefined ? undefined : () => child.budget.close());
      },
      now: () => recorded("now", Date.now),
      random: () => recorded("random", Math.random),
      close: () => close?.(),
    } as Context & { close(): void };
  }

  // ── The run ─────────────────────────────────────────────────────────────────
  const top: Limits = { grant, budget: new Budget(grant.tokens), until: grant.minutes * 60_000 };
  let ok = true, value: unknown, error: any;
  try {
    value = await o.script.default(context(top), input);
    if (fatal) throw fatal;
    const unasked = [...order].filter((k) => !ready.has(k));
    if (unasked.length) throw new Diverged(`the script finished without making ${unasked.length} call(s) its journal has, first ${unasked[0]}`);
  } catch (e) { ok = false; error = fatal ?? e; }
  over = true;
  stop.abort();
  clearTimeout(patience);
  const at = Date.now();
  stats.ms = at - started;
  journal.add({ t: "done", ok, value, at, ms: stats.ms, ...(!ok && { error: save(error), cause: error?.key }) });
  return { ok, value, error, stats };
}
