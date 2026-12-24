import { createHash } from "node:crypto";
import { appendFileSync, existsSync, mkdirSync, readFileSync, truncateSync } from "node:fs";
import { dirname } from "node:path";
import type { SavedError } from "./errors.ts";

export type Usage = { input: number; output: number; cached: number };
/** What counts against a grant: cache reads cost about a tenth, so they are kept apart. */
export const tokens = (u: Usage): number => u.input + u.output;

export type Begin = { t: "begin"; key: string; kind: "ask" | "act" | "wait"; hash: string; label: string; at: number; act_key?: string };
export type End = { t: "end"; key: string; ok: boolean; value?: unknown; error?: SavedError; usage?: Usage; thread?: string; at: number; ms: number };
export type Line =
  | { t: "run"; script: string; hash: string; input: unknown; meta: unknown; at: number }
  | { t: "attempt"; pid: number; at: number }
  | { t: "open"; key: string; hash: string; label: string }
  | { t: "value"; key: string; value: number }
  | Begin
  | End
  | { t: "done"; ok: boolean; value?: unknown; error?: SavedError; cause?: string; at: number; ms: number };

// Sorted keys, so two equal requests hash the same however they were built.
export function hash(value: unknown): string {
  const sorted = (_: string, v: any) => (v && typeof v === "object" && !Array.isArray(v) ? Object.fromEntries(Object.keys(v).sort().map((k) => [k, v[k]])) : v);
  return createHash("sha256").update(JSON.stringify(value, sorted) ?? "undefined").digest("hex").slice(0, 16);
}

/** One run's append-only record. Only whole lines count: a crash can leave half of the last one. */
export class Journal {
  readonly path: string;
  readonly lines: Line[] = [];

  constructor(path: string) {
    this.path = path;
    mkdirSync(dirname(path), { recursive: true });
    if (!existsSync(path)) return;
    const raw = readFileSync(path);
    const whole = raw.lastIndexOf(10) + 1;
    if (whole < raw.length) truncateSync(path, whole);
    this.lines = raw.subarray(0, whole).toString("utf8").split("\n").filter(Boolean).map((l) => JSON.parse(l));
  }

  add(line: Line): void {
    appendFileSync(this.path, JSON.stringify(line) + "\n");
    this.lines.push(line);
  }
}
