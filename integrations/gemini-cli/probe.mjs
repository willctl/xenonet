// Installs Gemini CLI, has it play a session against a made-up API (mock.mjs),
// resumes that session with its context compressed, starts once more so the
// session gets its title, and records what its chat records look like:
// contract/session.jsonl and contract/subagent.jsonl are the records, with
// made-up ids, times and folder and without what anybody said;
// contract/records.json is where they were and what was in them.
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const PACKAGE = "@google/gemini-cli";
const MODEL = "gemini-2.5-flash";
const ROOT = "/work/atlas";
// Any value works: only a session's own records are read back.
const START = Date.parse("2026-01-01T00:00:00.000Z");

const sorted = (set) => [...set].sort();
const lines = (file) => fs.readFileSync(file, "utf8").split("\n").filter(Boolean).map((l) => JSON.parse(l));

// Gives ids, times and paths the same made-up values every time, in the order
// they're met, and drops what was said.
function cleaner(root) {
  const ids = new Map();
  const times = new Map();
  const id = (v) => ids.get(v) ?? ids.set(v, `00000000-0000-4000-8000-${String(ids.size + 1).padStart(12, "0")}`).get(v);
  // `of` is whose time it is, so a record written twice keeps its time.
  const time = (v, of) => (v === undefined ? v : (times.get(of) ?? times.set(of, new Date(START + times.size * 1000).toISOString()).get(of)));
  const at = (v) => (typeof v === "string" ? v.split(root).join(ROOT) : v);
  let n = 0;
  const call = (c) => ({ id: id(c.id), name: c.name, args: "file_path" in c.args ? { file_path: at(c.args.file_path) } : {}, status: c.status, timestamp: time(c.timestamp, `${c.id} ${c.status}`) });
  const record = (r) => {
    const o = { ...r };
    if ("sessionId" in o) o.sessionId = id(o.sessionId);
    if ("projectHash" in o) o.projectHash = "0".repeat(64);
    if ("id" in o) o.id = id(o.id);
    for (const k of ["startTime", "lastUpdated"]) if (k in o) o[k] = time(o[k], `${k} ${n++}`);
    if ("timestamp" in o) o.timestamp = time(o.timestamp, r.id);
    if ("directories" in o) o.directories = o.directories.map(at);
    for (const k of ["content", "displayContent"]) if (k in o) o[k] = "";
    if ("toolCalls" in o) o.toolCalls = o.toolCalls.map(call);
    if ("memoryScratchpad" in o) o.memoryScratchpad = {};
    if ("$set" in o) o.$set = record(o.$set);
    if ("$rewindTo" in o) o.$rewindTo = id(o.$rewindTo);
    if ("$patch" in o) {
      const { updates, removeIds, orderIds, ...rest } = o.$patch;
      o.$patch = { ...rest, ...(updates && { updates: updates.map((u) => ({ id: id(u.id) })) }), ...(removeIds && { removeIds: removeIds.map(id) }), ...(orderIds && { orderIds: orderIds.map(id) }) };
    }
    return o;
  };
  return { record, id };
}

// The keys each kind of record had.
function shapes(records) {
  const keys = {};
  const add = (kind, o) => {
    keys[kind] ??= new Set();
    for (const k of Object.keys(o)) keys[kind].add(k);
  };
  const statuses = new Set();
  for (const r of records) {
    if (r.$set) add("$set", r.$set);
    else if (r.$patch) add("$patch", r.$patch);
    else if (r.$rewindTo) add("$rewindTo", r);
    else if ("id" in r) add(`message ${r.type}`, r);
    else add("metadata", r);
    for (const c of r.toolCalls ?? []) {
      add("toolCalls[]", c);
      statuses.add(c.status);
    }
  }
  return { keys: Object.fromEntries(sorted(Object.keys(keys)).map((k) => [k, sorted(keys[k])])), statuses: sorted(statuses) };
}

function walk(dir, at = "") {
  return fs.readdirSync(path.join(dir, at), { withFileTypes: true }).flatMap((e) => (e.isDirectory() ? walk(dir, path.join(at, e.name)) : [path.join(at, e.name)]));
}

const jsonl = (records) => records.map((r) => `${JSON.stringify(r)}\n`).join("");

export async function probe({ dir, versions, run }) {
  const pkg = path.join(dir, "pkg");
  fs.mkdirSync(pkg, { recursive: true });
  const got = await run("npm", ["install", "--prefix", pkg, "--ignore-scripts", "--omit=optional", "--no-audit", "--no-fund", `${PACKAGE}@${versions[PACKAGE]}`], { cwd: pkg });
  if (got.code !== 0) throw new Error(`npm couldn't install ${PACKAGE}: ${got.stderr.slice(-500)}`);
  const bin = path.join(pkg, "node_modules", PACKAGE, "bundle", "gemini.js");

  // The records go under GEMINI_CLI_HOME, not the home folder.
  const [home, cliHome, project, log] = ["home", "cli-home", "atlas", "api.ndjson"].map((n) => path.join(fs.realpathSync(dir), n));
  for (const d of [home, path.join(cliHome, ".gemini"), project]) fs.mkdirSync(d, { recursive: true });
  const settings = (model) => fs.writeFileSync(path.join(cliHome, ".gemini", "settings.json"), JSON.stringify({ security: { auth: { selectedType: "gemini-api-key" } }, privacy: { usageStatisticsEnabled: false }, telemetry: { enabled: false }, general: { enableAutoUpdate: false, enableAutoUpdateNotification: false }, model }));
  const turn = async (...args) => {
    const mock = fileURLToPath(new URL("mock.mjs", import.meta.url));
    const r = await run(process.execPath, [mock, bin, project, log, "--skip-trust", "--approval-mode", "yolo", "-m", MODEL, ...args], { cwd: project, home, clean: true, timeout: 60_000, env: { GEMINI_CLI_HOME: cliHome } });
    if (r.code !== 0) throw new Error(`gemini ${args.join(" ")} ended with ${r.code}: ${r.stderr.slice(-800)}`);
  };
  settings({});
  await turn("-p", "MAIN: write the files.");
  settings({ compressionThreshold: 0.000001 });
  await turn("--resume", "latest", "-p", "CONTINUE: go on.");
  // The next start gives the sessions before it their titles.
  await turn("--list-sessions");

  const tmp = path.join(cliHome, ".gemini", "tmp");
  const files = walk(tmp).map((f) => f.split(path.sep).join("/"));
  const mains = files.filter((f) => /^[^/]+\/chats\/[^/]+$/.test(f));
  const subs = files.filter((f) => /^[^/]+\/chats\/[^/]+\/[^/]+$/.test(f));
  if (mains.length !== 1 || subs.length !== 1) throw new Error(`expected a session's chat record and a subagent's, found: ${files.join(", ") || "none"}`);
  const [main, sub] = [lines(path.join(tmp, mains[0])), lines(path.join(tmp, subs[0]))];
  const root = fs.readFileSync(path.join(tmp, mains[0].split("/")[0], ".project_root"), "utf8").trim();
  const clean = cleaner(root);

  // Where they were, with each part that varies named.
  const named = (f, records) =>
    f
      .replace(/^[^/]+/, "<project>")
      .replace(main[0].sessionId, "<session id>")
      .replace(records[0].sessionId, "<session id>")
      .replace(/session-\d{4}-\d\d-\d\dT\d\d-\d\d-/, "session-<minute>-")
      .replace(records[0].sessionId.slice(0, 8), "<first 8 of the id>");
  const tools = new Map(lines(log).flatMap((r) => r.tools.map((t) => [t.name, t.args.sort()])));
  const EDITS = ["replace", "write_file"];
  return {
    files: {
      "contract/session.jsonl": jsonl(main.map(clean.record)),
      "contract/subagent.jsonl": jsonl(sub.map(clean.record)),
      "contract/records.json": {
        home: "GEMINI_CLI_HOME, else the home folder",
        files: { session: `.gemini/tmp/${named(mains[0], main)}`, subagent: `.gemini/tmp/${named(subs[0], sub)}`, project: root === project ? ".gemini/tmp/<project>/.project_root" : "not the project's folder" },
        ...shapes([...main, ...sub]),
        editTools: Object.fromEntries(EDITS.map((t) => [t, tools.get(t) ?? null])),
        tools: sorted(tools.keys()),
      },
    },
    notes: [],
  };
}
