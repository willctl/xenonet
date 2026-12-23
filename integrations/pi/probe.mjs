// Installs Pi, has it do one turn against a made-up API and shorten the
// session afterwards, and records what XenoNet reads of the session it kept
// (contract/session.jsonl, with made-up ids and times and nothing anybody
// said), every kind of entry its types name (contract/entries.json) and the
// options a sandbox starts it with (contract/cli.json).
import fs from "node:fs";
import http from "node:http";
import path from "node:path";

const PACKAGE = "@earendil-works/pi-coding-agent";
const START = Date.parse("2026-01-01T00:00:00.000Z");
const USED = { "--print": /^\s+--print, -p\s/m, "--": /^\s+--\s+End option parsing/m };
// The variables that move its sessions (pi.rs's `root`).
const DIRS = ["PI_CODING_AGENT_DIR", "PI_CODING_AGENT_SESSION_DIR"];

// Pi drops what it's doing when its input ends, so this keeps it open until
// the command has its answer.
const ASK = `const [cli, line, ...args] = process.argv.slice(1);
const pi = require("node:child_process").spawn(process.execPath, [cli, ...args], { stdio: ["pipe", "pipe", "inherit"] });
let said = "";
pi.stdout.on("data", (d) => { process.stdout.write(d); said += d; if (/"type":"response"/.test(said)) pi.stdin.end(); });
pi.on("exit", (code) => { process.exitCode = code; });
pi.stdin.write(line + "\\n");`;

const sorted = (list) => [...new Set(list)].sort();

// An OpenAI-compatible chat API that asks for one tool call, then answers.
function api() {
  const server = http.createServer((req, res) => {
    let body = "";
    req.on("data", (d) => (body += d));
    req.on("end", () => {
      const send = (o) => res.write(`data: ${JSON.stringify({ id: "c1", object: "chat.completion.chunk", created: 1, model: "made-up-1", ...o })}\n\n`);
      const say = (delta, finish_reason = null) => send({ choices: [{ index: 0, delta, finish_reason }] });
      res.writeHead(200, { "content-type": "text/event-stream" });
      if (!body.includes('"role":"tool"') && body.includes('"tools"')) {
        say({ role: "assistant", tool_calls: [{ index: 0, id: "call_1", type: "function", function: { name: "bash", arguments: '{"command":"echo hello"}' } }] });
        say({}, "tool_calls");
      } else {
        say({ role: "assistant", content: "Done." });
        say({}, "stop");
      }
      send({ choices: [], usage: { prompt_tokens: 100, completion_tokens: 20, total_tokens: 120 } });
      res.end("data: [DONE]\n\n");
    });
  });
  return new Promise((resolve) => server.listen(0, "127.0.0.1", () => resolve(server)));
}

function files(dir) {
  return fs.readdirSync(dir, { withFileTypes: true }).flatMap((e) => (e.isDirectory() ? files(path.join(dir, e.name)) : [path.join(dir, e.name)]));
}

// A session's lines as XenoNet reads them: what it uses, with made-up ids and
// times, and the names alone of the other fields.
function readable(lines) {
  const ids = new Map();
  const id = (v) => (v === null || v === undefined ? v : (ids.get(v) ?? ids.set(v, String(ids.size + 1).padStart(8, "0")).get(v)));
  const usage = (u) => u && { totalTokens: u.totalTokens, cost: { total: Number(u.cost.total.toFixed(6)) } };
  return lines.map((e, i) => {
    const out = { type: e.type };
    if ("version" in e) out.version = e.version;
    out.id = id(e.id);
    if ("parentId" in e) out.parentId = id(e.parentId);
    out.timestamp = new Date(START + i * 1000).toISOString();
    if ("cwd" in e) out.cwd = "/work/atlas";
    for (const k of ["provider", "modelId"]) if (k in e) out[k] = e[k];
    if ("usage" in e) out.usage = usage(e.usage);
    const m = e.message;
    if (m) {
      out.message = { role: m.role };
      for (const k of ["provider", "model", "toolCallId", "isError"]) if (k in m) out.message[k] = m[k];
      if (m.role === "assistant") out.message.content = m.content.map((c) => (c.type === "toolCall" ? { type: c.type, id: c.id } : { type: c.type }));
      if ("usage" in m) out.message.usage = usage(m.usage);
    }
    return out;
  });
}

// Each kind of entry in the package's own types, with its fields.
function entries(types) {
  const out = {};
  for (const [, name, body] of types.matchAll(/^export interface (Session\w*|\w+Entry)(?:<[^>]*>)?(?: extends \w+)? \{\n([\s\S]*?)^\}/gm)) {
    const kind = /^ {4}type: "(\w+)";/m.exec(body)?.[1];
    if (kind) out[kind] = sorted([...body.matchAll(/^ {4}(\w+)\??:/gm)].map((m) => m[1]));
    else if (name === "SessionEntryBase") out["*"] = sorted([...body.matchAll(/^ {4}(\w+)\??:/gm)].map((m) => m[1]));
  }
  return Object.fromEntries(sorted(Object.keys(out)).map((k) => [k, out[k]]));
}

export async function probe({ dir, versions, run }) {
  const npm = process.platform === "win32" ? "npm.cmd" : "npm";
  const got = await run(npm, ["install", "--prefix", dir, "--no-audit", "--no-fund", "--ignore-scripts", `${PACKAGE}@${versions[PACKAGE] ?? "latest"}`]);
  if (got.code !== 0) throw new Error(`npm couldn't install Pi: ${got.stderr.slice(-400)}`);
  const pkg = path.join(dir, "node_modules", PACKAGE);
  const cli = path.join(pkg, "dist/cli.js");
  const home = path.join(dir, "home");
  const project = path.join(dir, "atlas");
  fs.mkdirSync(path.join(home, ".pi/agent"), { recursive: true });
  fs.mkdirSync(project);
  const server = await api();
  try {
    const provider = { baseUrl: `http://127.0.0.1:${server.address().port}/v1`, apiKey: "made-up", api: "openai-completions", models: [{ id: "made-up-1", contextWindow: 32000, maxTokens: 1000, cost: { input: 1, output: 2, cacheRead: 0, cacheWrite: 0 } }] };
    fs.writeFileSync(path.join(home, ".pi/agent/models.json"), JSON.stringify({ providers: { "made-up": provider } }));
    // Kept small, so the turn is long enough to be shortened.
    fs.writeFileSync(path.join(home, ".pi/agent/settings.json"), JSON.stringify({ compaction: { keepRecentTokens: 1 } }));
    const node = (args) => run(process.execPath, args, { clean: true, home, cwd: project, timeout: 60_000 });
    const options = ["--offline", "--provider", "made-up", "--model", "made-up-1"];
    const pi = (args) => node([cli, ...options, ...args]);
    // As a sandbox starts it, with a task that looks like an option.
    const turn = await pi(["--print", "--", "- say hello"]);
    if (turn.code !== 0 || !turn.stdout.includes("Done.")) throw new Error(`Pi didn't finish its turn: ${turn.stderr.slice(-400)}`);
    const shorter = await node(["-e", ASK, "--", cli, JSON.stringify({ type: "compact" }), ...options, "--continue", "--mode", "rpc"]);
    const bare = await pi(["--print", "- say hello"]);
    const attached = await pi(["--print", "--", "@none.md say hello"]);
    const sessions = files(path.join(home, ".pi/agent/sessions"));
    if (sessions.length !== 1) throw new Error(`Pi kept ${sessions.length} sessions of one`);
    const lines = fs.readFileSync(sessions[0], "utf8").split("\n").filter(Boolean).map((l) => JSON.parse(l));
    if (!lines.some((l) => l.type === "compaction")) throw new Error(`Pi didn't shorten its session: ${(shorter.stdout + shorter.stderr).slice(-400)}`);
    const help = (await pi(["--help"])).stdout;
    const types = fs.readFileSync(path.join(pkg, "dist/core/session-manager.d.ts"), "utf8");
    const variables = fs.readFileSync(path.join(pkg, "docs/environment-variables.md"), "utf8");
    return {
      files: {
        "contract/session.jsonl": readable(lines).map((l) => `${JSON.stringify(l)}\n`).join(""),
        "contract/entries.json": { version: Number(/CURRENT_SESSION_VERSION = (\d+)/.exec(types)?.[1]), entries: entries(types) },
        "contract/cli.json": {
          options: Object.keys(USED).filter((k) => USED[k].test(help)),
          variables: DIRS.filter((d) => variables.includes(d)),
          sessions: path.relative(home, sessions[0]).split(path.sep).slice(0, 3).join("/"),
          file: path.basename(sessions[0]).replace(/\d/g, "0").replace(/_.*(?=\.jsonl)/, "_<id>"),
          // Why a task follows --, and why one that starts with @ can't.
          dashWithoutSeparator: bare.code === 0 ? "a task" : "an option",
          atAfterSeparator: attached.code === 0 ? "a task" : "a file",
        },
      },
      notes: [],
    };
  } finally {
    server.close();
    server.closeAllConnections();
  }
}
