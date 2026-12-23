import { createHash, randomUUID } from "node:crypto";
import { existsSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import { parseArgs } from "node:util";
import { acts } from "./acts.ts";
import { type Driver, claudeCode, codex, fake, sample } from "./drivers.ts";
import { type Script, run, send } from "./host.ts";
import { Journal, type Usage, tokens } from "./journal.ts";

const RUNS = join(dirname(fileURLToPath(import.meta.url)), "../.tmp/xeno-runs");
const USAGE = `node sdk/xeno.ts run <script> [--input json] [--run id] [--fake] [--redo key]
node sdk/xeno.ts show <run>
node sdk/xeno.ts send <run> <event> [json]`;

const { values: flag, positionals: [verb, what, ...rest] } = parseArgs({
  allowPositionals: true,
  options: { input: { type: "string" }, run: { type: "string" }, fake: { type: "boolean" }, redo: { type: "string", multiple: true } },
});
const count = (u: Usage) => `${tokens(u)} tokens (${u.input} in, ${u.output} out, ${u.cached} more read from cache)`;
const folder = (id: string): string => {
  if (!/^[\w-]+$/.test(id)) throw new Error(`"${id}" isn't a run id`);
  return join(RUNS, id);
};

if (verb === "run" && what) {
  const path = resolve(what);
  const script = (await import(pathToFileURL(path).href)) as Script;
  const id = flag.run ?? `${script.meta.name}-${randomUUID().slice(0, 8)}`;
  mkdirSync(RUNS, { recursive: true });
  // Runs hold prompts and answers, so git is told to leave them out.
  writeFileSync(join(RUNS, ".gitignore"), "*\n");
  const g = script.meta.grant;
  console.log(`run ${id}\ngrant ${g.harnesses.join(", ")}; ${g.tokens} tokens; ${g.minutes} minutes; acts ${g.acts?.join(", ") || "none"}${g.edits ? "; may edit files" : ""}`);
  let drivers: Record<string, Driver> = { "claude-code": claudeCode(), codex: codex() };
  // A dry run: every harness answers at once with a value that fits the schema.
  if (flag.fake) drivers = Object.fromEntries(g.harnesses.map((h) => [h, fake((turn) => (turn.schema ? sample(turn.schema) : "sample text"))]));
  for (const h of g.harnesses) {
    const found = await drivers[h]?.probe();
    console.log(found?.ok ? `${h} ${found.version}` : `${h}: ${found?.message ?? "no such harness"}`);
  }
  const r = await run({
    dir: folder(id), script, drivers, acts, progress: console.log, redo: flag.redo,
    source: createHash("sha256").update(readFileSync(path)).digest("hex").slice(0, 16),
    input: flag.input === undefined ? undefined : JSON.parse(flag.input),
  });
  const s = r.stats;
  console.log(`${s.live} asks sent: ${count(s.used)}, ${(s.ms / 1000).toFixed(1)}s`);
  if (s.replayed) console.log(`${s.replayed} asks from the journal: saved ${count(s.saved)}`);
  if (r.ok) console.log(typeof r.value === "string" ? r.value : JSON.stringify(r.value, null, 2));
  else console.log(`failed: ${r.error?.name}: ${r.error?.message}\nresume with --run ${id}`);
  process.exit(r.ok ? 0 : 1);
} else if (verb === "show" && what && existsSync(join(folder(what), "journal.jsonl"))) {
  const open = new Map<string, string>();
  for (const l of new Journal(join(folder(what), "journal.jsonl")).lines) {
    const at = "at" in l ? new Date(l.at).toISOString().slice(11, 19) : "        ";
    if (l.t === "run") console.log(`${at} ${l.script} (${l.hash}) ${JSON.stringify(l.input)}`);
    if (l.t === "attempt") console.log(`${at} attempt, pid ${l.pid}`);
    if (l.t === "begin") open.set(l.key, l.label);
    if (l.t === "end") {
      console.log(`${at} ${l.ok ? "✓" : "✗"} ${l.key}  ${open.get(l.key)}  ${l.usage ? `${tokens(l.usage)} tokens, ` : ""}${(l.ms / 1000).toFixed(1)}s${l.error ? `  ${l.error.message}` : ""}`);
      open.delete(l.key);
    }
    if (l.t === "done") console.log(`${at} ${l.ok ? "finished" : `failed: ${l.error?.message}`}`);
  }
  for (const [key, label] of open) console.log(`         ? ${key}  ${label}  begun, not finished`);
} else if (verb === "send" && what && rest[0]) {
  send(folder(what), rest[0], rest[1] === undefined ? null : JSON.parse(rest[1]));
} else {
  console.error(verb === "show" && what ? `no run ${what}` : USAGE);
  process.exit(2);
}
