// Installs Copilot CLI and has it write real session logs, with a made-up
// model on 127.0.0.1 in place of GitHub's (Copilot CLI takes a provider of
// one's own without signing in). What it wrote, cut down to what XenoNet
// reads and with ids, times and paths made even, is the contract, and
// adapters/copilot's tests read those very files.
import { spawn } from "node:child_process";
import fs from "node:fs";
import http from "node:http";
import path from "node:path";
import { fileURLToPath } from "node:url";

const HERE = fileURLToPath(import.meta.url);
const PACKAGE = "@github/copilot";

// The events adapters/copilot reads (EVENTS in its reader), and the fields.
const READ = {
  "session.start": ["sessionId", "version", "startTime", "selectedModel", "context"],
  "session.resume": ["selectedModel", "context"],
  "session.context_changed": ["cwd", "branch", "pendingGitContext"],
  "session.model_change": ["newModel"],
  "session.shutdown": ["codeChanges"],
  "tool.execution_start": ["toolCallId", "toolName", "arguments"],
  "tool.execution_complete": ["toolCallId", "success", "fileEdits"],
};
const ENVELOPE = ["id", "timestamp", "type", "data", "agentId", "occurredAt", "checkpoint", "ephemeral"];
const FOLDER = "/Users/ada/atlas";

export async function probe({ dir, versions, run }) {
  const installed = await run("npm", ["install", "--prefix", dir, "--no-audit", "--no-fund", `${PACKAGE}@${versions[PACKAGE]}`], { timeout: 100_000 });
  if (installed.code !== 0) throw new Error(`npm couldn't install ${PACKAGE}: ${installed.stderr.slice(-400)}`);
  // The model and Copilot CLI run in one clean command, so they share its network.
  const played = await run(process.execPath, [HERE, "--sessions", dir], { clean: true, home: path.join(dir, "home"), cwd: dir, timeout: 100_000 });
  if (played.code !== 0) throw new Error(`the sessions didn't run: ${played.stderr.slice(-800)}`);
  return JSON.parse(fs.readFileSync(path.join(dir, "answer.json"), "utf8"));
}

// ---- inside the clean command

// A model that says the next line of `script` each time it is asked, and
// keeps the tools it was offered.
function model(script, tools) {
  let n = 0;
  const server = http.createServer((req, res) => {
    let body = "";
    req.on("data", (c) => (body += c));
    req.on("end", () => {
      const ask = body ? JSON.parse(body) : {};
      for (const t of ask.tools ?? []) (tools[ask.model] ??= {})[(t.function ?? t.custom).name] = t.function?.parameters ?? t.custom;
      const calls = (ask.tools?.length ? script[n++] : null) ?? [];
      const tool_calls = calls.map(([name, args], index) => ({ index, id: `call_${n}_${index}`, type: "function", function: { name, arguments: typeof args === "string" ? args : JSON.stringify(args) } }));
      const base = { id: `m${n}`, object: "chat.completion.chunk", created: 1, model: ask.model };
      const chunk = (delta, finish_reason) => `data: ${JSON.stringify({ ...base, choices: [{ index: 0, delta, finish_reason }], usage: finish_reason ? { prompt_tokens: 100, completion_tokens: 10, total_tokens: 110 } : undefined })}\n\n`;
      res.setHeader("content-type", "text/event-stream");
      res.write(chunk(calls.length ? { role: "assistant", content: null, tool_calls } : { role: "assistant", content: "Done." }, null));
      res.end(`${chunk({}, calls.length ? "tool_calls" : "stop")}data: [DONE]\n\n`);
    });
  });
  return new Promise((ok) => server.listen(0, "127.0.0.1", () => ok({ url: `http://127.0.0.1:${server.address().port}/v1`, close: () => server.close() })));
}

function spawned(cmd, args, options) {
  return new Promise((ok, no) => {
    const child = spawn(cmd, args, { stdio: ["ignore", "pipe", "pipe"], ...options });
    let said = "";
    for (const s of [child.stdout, child.stderr]) s.on("data", (d) => (said += d));
    child.on("error", no);
    child.on("close", (code) => (code === 0 ? ok(said) : no(new Error(`${path.basename(cmd)} ended with ${code}: ${said.slice(-600)}`))));
  });
}

async function sessions(dir) {
  const work = path.join(dir, "atlas");
  const state = path.join(dir, "state");
  const tools = {};
  fs.mkdirSync(work, { recursive: true });
  fs.writeFileSync(path.join(work, "notes.txt"), "hello\n");
  await spawned("git", ["init", "-q", "-b", "main"], { cwd: work });
  const at = (f) => path.join(work, f);
  const turn = async (as, args, script, env = {}) => {
    const m = await model(script, tools);
    try {
      await spawned(path.join(dir, "node_modules", ".bin", process.platform === "win32" ? "copilot.cmd" : "copilot"), ["--allow-all", "--model", as, ...args], {
        cwd: work,
        shell: process.platform === "win32",
        env: { ...process.env, COPILOT_HOME: state, COPILOT_CACHE_HOME: path.join(dir, "cache"), COPILOT_OFFLINE: "true", COPILOT_AUTO_UPDATE: "false", COPILOT_PROVIDER_BASE_URL: m.url, COPILOT_PROVIDER_API_KEY: "made-up", ...env },
      });
    } finally {
      m.close();
    }
  };

  // One session: edits, one that doesn't apply, a subagent's, then a
  // resume with another model, whose edits are patches, the second of which
  // fails with its first file already written.
  const one = "0f3c2b1a-0000-4000-8000-000000000001";
  await turn("gpt-5.2", ["--session-id", one, "-p", "Add partial refunds"], [
    [["edit", { path: at("notes.txt"), old_str: "hello", new_str: "hello there" }]],
    [["create", { path: at("src/refund.ts"), file_text: "export {};\n" }]],
    [["edit", { path: at("missed.txt"), old_str: "not there", new_str: "x" }]],
    [["task", { description: "Write a file", prompt: "Write a file", agent_type: "general-purpose", name: "writer", mode: "sync" }]],
    [["create", { path: at("sub.txt"), file_text: "x\n" }]],
  ]);
  await turn("gpt-5.2-codex", [`--resume=${one}`, "-p", "Again"], [
    [["apply_patch", "*** Begin Patch\n*** Update File: notes.txt\n*** Move to: moved.txt\n@@\n-hello there\n+hello again\n*** Add File: added.txt\n+x\n*** End Patch\n"]],
    [["apply_patch", "*** Begin Patch\n*** Add File: partly.txt\n+x\n*** Update File: moved.txt\n@@\n-not there\n+x\n*** End Patch\n"]],
  ]);

  // Another, whose log is put aside as it grows.
  const two = "0f3c2b1a-0000-4000-8000-000000000002";
  await turn("gpt-5.2", ["--session-id", two, "--name", "It's: long", "-p", "Go on"], Array.from({ length: 24 }, (_, i) => [["create", { path: at(`f${i}.txt`), file_text: "x".repeat(4000) }]]), {
    COPILOT_SESSION_EVENT_LOG_ROTATION_BYTES: "60000",
  });

  const folder = (id) => path.join(state, "session-state", id);
  const log = (id, keep) => tidy(fs.readFileSync(path.join(folder(id), "events.jsonl"), "utf8"), id, work, keep);
  const about = (id) =>
    fs
      .readFileSync(path.join(folder(id), "workspace.yaml"), "utf8")
      .split("\n")
      .filter((l) => /^(id|cwd|branch|name|user_named):/.test(l))
      .map((l) => l.replace(work, FOLDER) + "\n")
      .join("");
  const names = (list) => list.map((f) => f.replace(/^events\.\d+\.jsonl$/, "events.<n>.jsonl")).filter((f) => /^(events.*jsonl|workspace\.yaml)$/.test(f));
  const files = {
    "contract/session-events.json": schema(dir),
    "contract/edited/events.jsonl": log(one),
    "contract/edited/workspace.yaml": about(one),
    // The first of the edits stand for the rest.
    "contract/rotated/events.jsonl": log(two, (e) => !/^tool/.test(e.type) || /^call_[12]_/.test(e.data.toolCallId)),
    "contract/rotated/workspace.yaml": about(two),
    "contract/tools.json": Object.fromEntries(
      Object.entries(tools)
        .sort()
        .map(([as, offered]) => [
          as,
          {
            offered: Object.keys(offered).sort(),
            edits: Object.fromEntries(["apply_patch", "create", "edit"].filter((t) => offered[t]).map((t) => [t, offered[t].properties ? Object.keys(offered[t].properties).sort() : "a patch"])),
          },
        ]),
    ),
    "contract/files.json": { "session-state/<id>": [...new Set(names(fs.readdirSync(folder(two))))].sort() },
  };
  fs.writeFileSync(path.join(dir, "answer.json"), JSON.stringify({ files, notes: [] }));
}

// A log with only what's read, its ids and times put in order.
function tidy(text, session, work, keep = () => true) {
  const ids = new Map([[session, session]]);
  const id = (was) => ids.get(was) ?? ids.set(was, `0f3c2b1a-0000-4000-9000-${String(ids.size).padStart(12, "0")}`).get(was);
  const time = (i) => new Date(Date.parse("2026-10-16T12:00:00.000Z") + i * 1000).toISOString();
  const pick = (from, keys) => Object.fromEntries(keys.filter((k) => from[k] !== undefined).map((k) => [k, from[k]]));
  const lines = text
    .split("\n")
    .filter(Boolean)
    .map((l) => JSON.parse(l))
    .filter((e) => READ[e.type])
    .map((e) => ({ ...e, data: pick(e.data, READ[e.type]) }))
    .filter(keep);
  return lines
    .map((e, i) => {
      const o = pick(e, ENVELOPE);
      Object.assign(o, { id: id(e.id), timestamp: time(i + 1) });
      if (o.agentId) o.agentId = id(e.agentId);
      if (o.occurredAt) o.occurredAt = time(i + 0.5);
      if (o.data.startTime) o.data.startTime = time(0);
      if (o.data.arguments?.file_text) o.data.arguments.file_text = "x";
      // How many files were written before a log was put aside isn't the point.
      if (o.data.codeChanges) o.data.codeChanges = { filesModified: o.data.codeChanges.filesModified?.filter((f) => !/[\\/]f([2-9]|\d\d)\.txt$/.test(f)) };
      return JSON.stringify(o).replaceAll(JSON.stringify(work).slice(1, -1), FOLDER) + "\n";
    })
    .join("");
}

// What the package's own schema says of the events that are read: whether
// each is written to the log, and the fields' types.
function schema(dir) {
  const cache = path.join(dir, "cache");
  const file = fs.readdirSync(cache, { recursive: true }).find((f) => path.basename(f) === "session-events.schema.json");
  const { definitions } = JSON.parse(fs.readFileSync(path.join(cache, file), "utf8"));
  const seen = (v) => (v?.$ref ? seen(definitions[v.$ref.split("/").pop()]) : v);
  const type = (v) => {
    const s = seen(v) ?? {};
    if (s.properties) return Object.fromEntries(Object.keys(s.properties).sort().filter((k) => ["cwd", "branch", "filesModified", "path"].includes(k)).map((k) => [k, type(s.properties[k])]));
    if (s.items) return `${JSON.stringify(type(s.items)).replaceAll('"', "")}[]`;
    return s.type ?? "any";
  };
  const events = {};
  for (const d of Object.values(definitions)) {
    const name = d.properties?.type?.const;
    if (!d.properties?.data || !(READ[name] || name === "session.title_changed")) continue;
    const data = seen(d.properties.data);
    events[name] = {
      logged: d.properties.ephemeral?.const !== true,
      data: Object.fromEntries((READ[name] ?? ["title"]).map((k) => [k, data.properties[k] ? `${JSON.stringify(type(data.properties[k])).replaceAll('"', "")}${data.required?.includes(k) ? "" : "?"}` : "gone"])),
    };
  }
  return Object.fromEntries(Object.entries(events).sort());
}

if (process.argv[1] && path.resolve(process.argv[1]) === HERE && process.argv[2] === "--sessions") await sessions(process.argv[3]);
