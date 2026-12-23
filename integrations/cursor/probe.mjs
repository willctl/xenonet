// What XenoNet's Cursor hook depends on, from Cursor's own published
// packages: @cursor/sdk has the agent and its hooks, and runs here with no
// account (live.mjs). The desktop app can't be installed without a Mac or
// its download server, so of it there's only Homebrew's cask.
import fs from "node:fs/promises";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { cask } from "./cask.mjs";

const HERE = path.dirname(fileURLToPath(import.meta.url));
const HOOK = path.join(HERE, "../../scripts/cursor/hook.mjs");
// The events in the order the recorded turn has them: hooks run side by
// side, so the order they write in isn't always it.
const ORDER = ["sessionStart", "beforeSubmitPrompt", "preToolUse", "afterFileEdit", "postToolUse", "subagentStart", "subagentStop", "stop", "sessionEnd"];

export async function probe({ dir, versions, run }) {
  const at = (...p) => path.join(dir, ...p);
  const [sdk, project, home] = [at("node_modules/@cursor/sdk"), at("atlas"), at("home")];
  for (const d of [project, path.join(home, ".cursor")]) await fs.mkdir(d, { recursive: true });
  const got = await run("npm", ["i", "--prefix", dir, "--ignore-scripts", "--no-audit", "--no-fund", `@cursor/sdk@${versions["@cursor/sdk"]}`], { cwd: dir });
  if (got.code !== 0) throw new Error(`npm couldn't install @cursor/sdk: ${got.stderr.slice(-400)}`);

  // What the package's code says: the events there are, and where it reads
  // hooks.json for the whole machine.
  const dist = path.join(sdk, "dist/esm");
  let code = "";
  for (const f of (await fs.readdir(dist)).sort()) if (f.endsWith(".js")) code += await fs.readFile(path.join(dist, f), "utf8");
  const events = [...(code.match(/\{beforeShellExecution:"beforeShellExecution"[^}]*\}/)?.[0] ?? "").matchAll(/:"(\w+)"/g)].map((m) => m[1]).sort();
  if (!events.length) throw new Error("the package's list of hook events isn't where it was");

  // Every hook writes its input to one file, and XenoNet's own to another.
  // A line at a time, whole: hooks run side by side.
  const tee = at("tee.mjs");
  await fs.writeFile(tee, `import fs from "node:fs";\nfs.appendFileSync(process.argv[2], JSON.stringify(JSON.parse(fs.readFileSync(0, "utf8"))) + "\\n");\nconsole.log("{}");\n`);
  const [raw, ours] = [at("raw.ndjson"), at("ours.ndjson")];
  const hooks = Object.fromEntries(events.map((e) => [e, [{ command: `node "${tee}" "${raw}"` }, { command: `node "${HOOK}" "${ours}"` }]]));
  await fs.writeFile(path.join(home, ".cursor/hooks.json"), JSON.stringify({ version: 1, hooks }));
  const live = await run("node", [path.join(HERE, "live.mjs"), sdk, project], { cwd: project, home, clean: true, timeout: 90000 });
  if (live.code !== 0) throw new Error(`Cursor's agent didn't finish its turn: ${(live.stderr + live.stdout).slice(-600)}`);
  const { conversations } = JSON.parse(live.stdout.trim().split("\n").at(-1));

  // The same names each time: made-up ids, folder and times.
  const ids = ["6b0e5f1c-0000-4000-8000-000000000001", "6b0e5f1c-0000-4000-8000-000000000002"];
  const clean = (text) => conversations.reduce((t, id, i) => t.replaceAll(id, ids[i]), text).replaceAll(project, "/w/atlas");
  const read = async (file) =>
    clean(await fs.readFile(file, "utf8"))
      .split("\n")
      .filter(Boolean)
      .map((l) => JSON.parse(l))
      .map((v, i) => ({ v, i, rank: ORDER.indexOf(v.hook_event_name) * 2 + (v.conversation_id === ids[1] ? 1 : 0) }))
      .sort((a, b) => a.rank - b.rank || a.i - b.i)
      .map((x) => x.v);

  const inputs = {};
  for (const v of await read(raw)) {
    const fields = (inputs[v.hook_event_name] ??= {});
    for (const [k, x] of Object.entries(v)) fields[k] = x === null ? "null" : Array.isArray(x) ? "array" : typeof x;
  }
  const sorted = (o) => Object.fromEntries(Object.entries(o).sort(([a], [b]) => (a < b ? -1 : 1)));
  const lines = (await read(ours)).map((v, i) => JSON.stringify({ ...v, at: new Date(Date.UTC(2026, 9, 16, 12, 0, i)).toISOString() }));
  return {
    files: {
      "contract/hook-events.json": events,
      "contract/hook-input.json": sorted(Object.fromEntries(Object.entries(inputs).map(([k, v]) => [k, sorted(v)]))),
      "contract/hook-lines.ndjson": lines.join("\n") + "\n",
      "contract/app.json": await cask(run, "grok-build-app"),
    },
    notes: [],
  };
}
