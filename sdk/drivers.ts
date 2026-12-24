import { spawn } from "node:child_process";
import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { createInterface } from "node:readline";
import { HarnessFailure, type FailureKind } from "./errors.ts";
import type { Usage } from "./journal.ts";

export type Turn = {
  prompt: string;
  model?: string;
  instructions?: string;
  /** An existing folder. The host always names one. */
  cwd: string;
  tools: "none" | "read" | "edit";
  schema?: Record<string, unknown>;
  /** The conversation to go on from, as the last turn's `ended` gave it. */
  thread?: string;
  signal: AbortSignal;
};
export type Event =
  | { type: "text"; text: string }
  | { type: "tool"; name: string }
  /** What the turn has used so far, so the host can stop one that runs past its grant. */
  | { type: "usage"; usage: Usage }
  /** The last event, once. */
  | { type: "ended"; ok: true; text: string; value?: unknown; usage: Usage; thread?: string }
  | { type: "ended"; ok: false; kind: FailureKind; message: string; usage: Usage; thread?: string };
export interface Driver {
  probe(): Promise<{ ok: true; version: string } | { ok: false; kind: FailureKind; message: string }>;
  run(turn: Turn): AsyncIterable<Event>;
}

const none: Usage = { input: 0, output: 0, cached: 0 };

/** Which failure a harness's own words describe. */
export function classify(said: string): FailureKind {
  if (/rate.?limit|usage limit|hit your .*limit|\b429\b|overloaded|\b529\b/i.test(said)) return "rate_limited";
  if (/log ?in|logged out|sign(ed)? ?(in|out)|unauthori[sz]ed|authentication|invalid api key|\b401\b/i.test(said)) return "signed_out";
  return "crashed";
}

/** A program to run: its name or path, or that and the arguments that always come first. */
export type Program = string | [string, ...string[]];
const parts = (program: Program): [string, ...string[]] => (typeof program === "string" ? [program] : program);
const named = (program: Program) => parts(program).join(" ");

// A program that prints a JSON object per line. The prompt goes in on stdin, where `ps` can't show it
// and no length limit cuts it.
async function* jsonLines(program: Program, args: string[], turn: Turn, end: { code?: number | null; stderr: string; missing?: boolean }): AsyncGenerator<any> {
  const env = { ...process.env };
  // Whose account pays, and that this runs inside another Claude Code (as xenolith's claude.rs).
  for (const k of ["CLAUDECODE", "CLAUDE_CODE_ENTRYPOINT", "ANTHROPIC_API_KEY", "ANTHROPIC_AUTH_TOKEN"]) delete env[k];
  const [file, ...first] = parts(program);
  const child = spawn(file, [...first, ...args], { cwd: turn.cwd, env, stdio: ["pipe", "pipe", "pipe"], signal: turn.signal, killSignal: "SIGTERM" });
  const closed = new Promise<void>((done) => {
    child.on("error", (e: NodeJS.ErrnoException) => {
      end.missing ||= e.code === "ENOENT";
      if (child.pid === undefined) done();
    });
    child.on("close", (code) => { end.code = code; done(); });
  });
  child.stderr.on("data", (d) => { end.stderr = (end.stderr + d).slice(-4000); });
  child.stdin.on("error", () => {});
  child.stdin.end(turn.prompt);
  try {
    for await (const line of createInterface({ input: child.stdout })) {
      if (!line.startsWith("{")) continue;
      try { yield JSON.parse(line); } catch { /* a cut-off line; the exit code tells the rest */ }
    }
    await closed;
  } finally {
    child.kill("SIGTERM");
  }
}

function broke(program: Program, turn: Turn, end: { code?: number | null; stderr: string; missing?: boolean }, usage: Usage): Event {
  if (end.missing) return { type: "ended", ok: false, kind: "not_installed", message: `${named(program)} isn't installed`, usage };
  if (turn.signal.aborted) return { type: "ended", ok: false, kind: "timed_out", message: `${named(program)} was stopped before it answered`, usage };
  return { type: "ended", ok: false, kind: classify(end.stderr), message: end.stderr.trim() || `${named(program)} ended with code ${end.code} and no answer`, usage };
}

async function version(program: Program): ReturnType<Driver["probe"]> {
  return new Promise((done) => {
    const [file, ...first] = parts(program);
    const child = spawn(file, [...first, "--version"], { stdio: ["ignore", "pipe", "ignore"] });
    let out = "";
    child.stdout.on("data", (d) => { out += d; });
    child.on("error", () => done({ ok: false, kind: "not_installed", message: `${named(program)} isn't installed` }));
    child.on("close", () => done({ ok: true, version: out.trim() }));
  });
}

export function claudeArgs(turn: Turn): string[] {
  const tools = { none: "", read: "Read,Glob,Grep", edit: "Read,Glob,Grep,Edit,Write" }[turn.tools];
  return [
    "-p", "--output-format", "stream-json", "--verbose",
    // None of the person's settings (and with them hooks and plugins), MCP servers or skills.
    "--setting-sources", "", "--strict-mcp-config", "--disable-slash-commands",
    "--tools", tools, "--permission-mode", turn.tools === "edit" ? "acceptEdits" : "dontAsk",
    "--system-prompt", turn.instructions ?? "Do what the message asks, briefly and exactly.",
    ...(turn.model ? ["--model", turn.model] : []),
    ...(turn.schema ? ["--json-schema", JSON.stringify(turn.schema)] : []),
    // A fork leaves the journaled conversation as it was, so a turn that was cut off half way
    // isn't in the history its rerun starts from.
    ...(turn.thread ? ["--resume", turn.thread, "--fork-session"] : []),
  ];
}

export function claudeCode(program: Program = "claude"): Driver {
  const read = (u: any): Usage => ({ input: (u?.input_tokens ?? 0) + (u?.cache_creation_input_tokens ?? 0), output: u?.output_tokens ?? 0, cached: u?.cache_read_input_tokens ?? 0 });
  return {
    probe: () => version(program),
    async *run(turn) {
      const end = { stderr: "" };
      // The same message comes in several `assistant` lines, each with its usage so far.
      const seen = new Map<string, Usage>();
      const sum = () => [...seen.values()].reduce((a, b) => ({ input: a.input + b.input, output: a.output + b.output, cached: a.cached + b.cached }), none);
      for await (const m of jsonLines(program, claudeArgs(turn), turn, end)) {
        if (m.type === "assistant") {
          seen.set(m.message.id, read(m.message.usage));
          for (const c of m.message.content) {
            if (c.type === "text") yield { type: "text", text: c.text };
            if (c.type === "tool_use" && c.name !== "StructuredOutput") yield { type: "tool", name: c.name };
          }
          yield { type: "usage", usage: sum() };
        }
        if (m.type === "result") {
          const usage = read(m.usage);
          if (m.is_error || m.subtype !== "success") {
            const said = String(m.result ?? m.errors?.join("; ") ?? m.subtype);
            const kind = /structured.?output/i.test(`${m.subtype} ${said}`) ? "bad_output" : classify(said);
            yield { type: "ended", ok: false, kind, message: said, usage, thread: m.session_id };
          } else yield { type: "ended", ok: true, text: m.result ?? "", value: m.structured_output, usage, thread: m.session_id };
          return;
        }
      }
      yield broke(program, turn, end, sum());
    },
  };
}

/** UNTESTED: written from Codex's documentation, on a machine without it. */
export function codex(program: Program = "codex"): Driver {
  return {
    probe: () => version(program),
    async *run(turn) {
      let dir = "";
      const args = ["exec", ...(turn.thread ? ["resume", turn.thread] : []), "--json", "--skip-git-repo-check", "-c", `sandbox_mode="${turn.tools === "edit" ? "workspace-write" : "read-only"}"`];
      if (turn.model) args.push("--model", turn.model);
      if (turn.schema) {
        dir = mkdtempSync(join(tmpdir(), "xeno-schema-"));
        const file = join(dir, "schema.json");
        writeFileSync(file, JSON.stringify(turn.schema));
        args.push("--output-schema", file);
      }
      const end = { stderr: "" };
      let text = "", thread = turn.thread;
      const prompt = turn.instructions ? `${turn.instructions}\n\n${turn.prompt}` : turn.prompt;
      try {
        for await (const m of jsonLines(program, [...args, "-"], { ...turn, prompt }, end)) {
          if (m.type === "thread.started") thread = m.thread_id;
          if (m.type === "item.completed" && m.item.type === "agent_message") yield { type: "text", text: (text = m.item.text) };
          if (m.type === "turn.failed") {
            const said = String(m.error?.message);
            yield { type: "ended", ok: false, kind: classify(said), message: said, usage: none, thread };
            return;
          }
          if (m.type === "turn.completed") {
            const u = m.usage;
            let value: unknown;
            if (turn.schema) try { value = JSON.parse(text); } catch { /* the host asks for a repair */ }
            yield { type: "ended", ok: true, text, value, usage: { input: u.input_tokens - u.cached_input_tokens, output: u.output_tokens, cached: u.cached_input_tokens }, thread };
            return;
          }
        }
        yield broke(program, turn, end, none);
      } finally {
        if (dir) rmSync(dir, { recursive: true, force: true });
      }
    },
  };
}

/** A harness played by a function: it returns the answer (text, or a value when the turn has a
 * schema) or throws a HarnessFailure. Each turn costs `cost` tokens. */
export function fake(answer: (turn: Turn) => unknown, cost = 100): Driver {
  let n = 0;
  return {
    probe: async () => ({ ok: true, version: "fake" }),
    async *run(turn) {
      const usage = { input: cost, output: 0, cached: 0 };
      const thread = `${turn.thread ?? "fake"}.${++n}`;
      try {
        const said = await answer(turn);
        const text = typeof said === "string" ? said : JSON.stringify(said);
        yield { type: "usage", usage };
        yield { type: "ended", ok: true, text, value: turn.schema ? said : undefined, usage, thread };
      } catch (e) {
        yield { type: "ended", ok: false, kind: e instanceof HarnessFailure ? e.kind : "crashed", message: (e as Error).message, usage, thread };
      }
    },
  };
}

/** A plausible value for a schema, for a dry run of a script nobody has written answers for. */
export function sample(json: any): unknown {
  if (json.enum) return json.enum[0];
  if (json.type === "object") return Object.fromEntries(Object.entries(json.properties).map(([k, s]) => [k, sample(s)]));
  if (json.type === "array") return [sample(json.items), sample(json.items)];
  return { string: "sample text", number: 1, boolean: true }[json.type as string];
}
