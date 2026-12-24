// Installs the Agent SDK, has it list and read made-up transcripts of many
// shapes, and keeps what it answers. adapters/claude-code/tests/agent_sdk.rs
// holds XenoNet's own reader to these answers.
//
// Run by itself, it checks more: a file of cases made up by a seed, for
// XENONET_SDK_CASES=<out> cargo test -p xenonet-claude-code --test agent_sdk
// Run it where the SDK can reach nothing and find no sign-in.
//   node integrations/claude-agent-sdk/probe.mjs <the SDK's sdk.mjs> <scratch folder> <out> [count] [seed]
import { execFileSync } from "node:child_process";
import { mkdirSync, readFileSync, utimesSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { madeUp, shapes } from "./cases.mjs";

const PACKAGE = "@anthropic-ai/claude-agent-sdk";
const ANSWERS = join(dirname(fileURLToPath(import.meta.url)), "answers.mjs");

const text = (l) => (typeof l === "string" ? l : JSON.stringify(l)) + "\n";
const content = (lines) => lines.map((l) => (l.times === undefined ? text(l) : text(l.line).repeat(l.times))).join("");

function write(projects, cases) {
  for (const s of cases.flatMap((c) => c.sessions)) {
    const folder = join(projects, s.folder);
    const beside = join(folder, s.id);
    mkdirSync(beside, { recursive: true });
    if (s.sidecar) writeFileSync(join(beside, "custom-title.json"), JSON.stringify(s.sidecar));
    if (s.archived) writeFileSync(join(beside, "archived.json"), JSON.stringify(s.archived));
    const file = join(folder, `${s.id}.jsonl`);
    writeFileSync(file, content(s.lines));
    utimesSync(file, s.mtime, s.mtime);
  }
}

// Of a message, what XenoNet shows; the rest of what the SDK says of one
// (contract/fields.json) isn't read.
const shown = ({ type, uuid, message, timestamp }) => ({ type, uuid, message, timestamp });

/** Each case with the SDK's answers: its listing, newest first, and each
 * session's messages. `ask` runs answers.mjs in `home`. */
async function answered(cases, home, ask) {
  write(join(home, ".claude", "projects"), cases);
  const ids = join(home, "ids.json");
  writeFileSync(ids, JSON.stringify([...new Set(cases.flatMap((c) => c.sessions.map((s) => s.id)))]));
  const { listing, messages } = JSON.parse(await ask(ids));
  return cases.map((c) => {
    const own = [...new Set(c.sessions.map((s) => s.id))];
    return { ...c, listing: listing.filter((l) => own.includes(l.sessionId)), messages: Object.fromEntries(own.map((id) => [id, messages[id].map(shown)])) };
  });
}

// What a plan's window says in the SDK's own answer about usage, which it
// takes from the endpoint XenoNet asks.
function windowFields(types) {
  const answer = types.slice(types.indexOf("export declare type SDKControlGetUsageResponse = {"));
  const body = /\n {8}five_hour\?: \{\n([\s\S]*?)\n {8}\}/.exec(answer)?.[1] ?? "";
  return [...body.matchAll(/^ {12}(\w+\??): (.+);$/gm)].map((m) => `${m[1]}: ${m[2]}`).sort();
}

// A type's own fields in the SDK's declarations, `?` where one can be left out.
function fields(types, name) {
  const body = new RegExp(`export declare type ${name} = \\{\\n([\\s\\S]*?)\\n\\};`).exec(types)?.[1] ?? "";
  return [...body.replace(/\/\*[\s\S]*?\*\//g, "").matchAll(/^ {4}(\w+\??): (.+);$/gm)].map((m) => `${m[1]}: ${m[2]}`).sort();
}

export async function probe({ dir, versions, run }) {
  const installed = await run("npm", ["install", "--prefix", dir, "--omit=optional", "--ignore-scripts", "--no-audit", "--no-fund", `${PACKAGE}@${versions[PACKAGE]}`], { timeout: 100_000 });
  if (installed.code !== 0) throw new Error(`${PACKAGE} didn't install: ${installed.stderr}`);
  const root = join(dir, "node_modules", ...PACKAGE.split("/"));
  const home = join(dir, "home");
  const cases = await answered(shapes(), home, async (ids) => {
    const r = await run(process.execPath, [ANSWERS, join(root, "sdk.mjs"), ids], { home, clean: true, cwd: dir, timeout: 60_000 });
    if (r.code !== 0) throw new Error(`the SDK didn't answer: ${r.stderr}`);
    return r.stdout;
  });
  const types = readFileSync(join(root, "sdk.d.ts"), "utf8").replaceAll("\r\n", "\n");
  return {
    files: {
      // A case a line, so a change shows as the case it's in.
      "contract/sessions.json": `{ "cases": [\n${cases.map((c) => JSON.stringify(c)).join(",\n")}\n] }\n`,
      "contract/fields.json": { SDKSessionInfo: fields(types, "SDKSessionInfo"), SessionMessage: fields(types, "SessionMessage"), usageWindow: windowFields(types) },
    },
    notes: [`Claude Code ${JSON.parse(readFileSync(join(root, "manifest.json"), "utf8")).version} is the CLI this SDK ships`],
  };
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  const [, , sdk, home, out, count = "500", seed = "1"] = process.argv;
  const env = { PATH: process.env.PATH, HOME: home };
  const cases = await answered(madeUp(+count, +seed), home, (ids) => execFileSync(process.execPath, [ANSWERS, sdk, ids], { env, maxBuffer: 1 << 30 }));
  writeFileSync(out, JSON.stringify({ cases }));
}
