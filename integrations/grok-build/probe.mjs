// What XenoNet depends on of Grok Build, asked of the real CLI: its flags,
// the hooks and MCP server it reads from the settings XenoNet writes, each
// hook event's fields, what a headless run prints, the session files it
// leaves, and what it says as an ACP agent. A made-up chat API on
// 127.0.0.1 stands in for the model, with a made-up key, so nothing signs
// in and nothing leaves the machine but the npm install.
import fs from "node:fs";
import http from "node:http";
import path from "node:path";

const PACKAGE = "@xai-official/grok";

// The hook events XenoNet connects, with their matchers, as the registry
// has them, and the two that show whose id a subagent's events carry.
const { APPS } = await import(new URL("../../src/shared/apps.js", import.meta.url));
const connected = APPS.find((a) => a.id === "grok").connect.events;
const recorded = [...connected, ["SubagentStart"], ["SubagentStop"]];

// The model: calls each tool the prompt names in turn, then says it's done.
function model() {
  const said = (m) => (typeof m.content === "string" ? m.content : (m.content ?? []).map((c) => c.text ?? "").join("\n"));
  const server = http.createServer((req, res) => {
    let body = "";
    req.on("data", (d) => (body += d)).on("end", () => {
      let ask = {};
      try {
        ask = JSON.parse(body);
      } catch {}
      if (!req.url.includes("chat/completions")) return res.writeHead(404).end();
      const messages = ask.messages ?? [];
      const from = messages.findLastIndex((m) => m.role === "user" && /CALL |SAY /.test(said(m)));
      const calls = from < 0 ? [] : [...said(messages[from]).matchAll(/CALL (\S+) (\{.*\})/g)];
      const call = calls[messages.slice(from).filter((m) => m.role === "assistant" && m.tool_calls).length];
      const base = { id: "made-up", object: "chat.completion.chunk", created: 1791201600, model: "mock" };
      const usage = { prompt_tokens: 1000, completion_tokens: 20, total_tokens: 1020, prompt_tokens_details: { cached_tokens: 400 } };
      if (!ask.stream) {
        const choices = [{ index: 0, message: { role: "assistant", content: "Made-up title" }, finish_reason: "stop" }];
        return res.writeHead(200, { "content-type": "application/json" }).end(JSON.stringify({ ...base, object: "chat.completion", choices, usage }));
      }
      const deltas = call
        ? [{ role: "assistant", content: "Working on it." }, { tool_calls: [{ index: 0, id: `call_${from}_${call.index}`, type: "function", function: { name: call[1], arguments: call[2] } }] }]
        : [{ role: "assistant", reasoning_content: "Thinking." }, { content: "All done." }];
      res.writeHead(200, { "content-type": "text/event-stream" });
      for (const delta of deltas) res.write(`data: ${JSON.stringify({ ...base, choices: [{ index: 0, delta, finish_reason: null }] })}\n\n`);
      res.end(`data: ${JSON.stringify({ ...base, choices: [{ index: 0, delta: {}, finish_reason: call ? "tool_calls" : "stop" }], usage })}\n\ndata: [DONE]\n\n`);
    });
  });
  return new Promise((done) => server.listen(0, "127.0.0.1", () => done(server)));
}

const HOOK = `import fs from "node:fs";
let b = "";
process.stdin.on("data", (d) => (b += d)).on("end", () => fs.appendFileSync(process.argv[2], b.trim() + "\\n"));
`;
const MCP = `import fs from "node:fs";
import rl from "node:readline";
fs.writeFileSync(process.argv[2], JSON.stringify(Object.keys(process.env).filter((k) => k.startsWith("GROK_")).sort()));
const tool = { name: "send", description: "Send a message", inputSchema: { type: "object", properties: { to: { type: "string" } } } };
rl.createInterface({ input: process.stdin }).on("line", (l) => {
  const m = JSON.parse(l);
  if (m.id === undefined) return;
  const result = { initialize: { protocolVersion: m.params?.protocolVersion, capabilities: { tools: {} }, serverInfo: { name: "x", version: "1" } }, "tools/list": { tools: [tool] }, "tools/call": { content: [{ type: "text", text: "sent" }] } }[m.method] ?? {};
  process.stdout.write(JSON.stringify({ jsonrpc: "2.0", id: m.id, result }) + "\\n");
});
`;

const lines = (file) => (fs.existsSync(file) ? fs.readFileSync(file, "utf8").split("\n").filter(Boolean).map((l) => JSON.parse(l)) : []);
const kind = (v) => (v === null ? "null" : Array.isArray(v) ? "array" : typeof v);
const sorted = (o) => Object.fromEntries(Object.entries(o).sort(([a], [b]) => (a < b ? -1 : 1)));

// The fields of some records, each with the types it was seen with, down
// to `depth`: { "a": "string", "a.b": "number" }. What isn't in every
// record has a "?".
function fields(records, depth = 1) {
  const seen = new Map();
  const walk = (v, at, left) => {
    for (const [k, x] of Object.entries(v)) {
      const name = at + k;
      const f = seen.get(name) ?? { types: new Set(), n: 0 };
      f.types.add(kind(x));
      f.n++;
      seen.set(name, f);
      if (left > 1 && kind(x) === "object") walk(x, `${name}.`, left - 1);
    }
  };
  for (const r of records) walk(r, "", depth);
  return sorted(Object.fromEntries([...seen].map(([k, f]) => [k, [...f.types].sort().join("|") + (f.n < records.length ? "?" : "")])));
}

function by(records, key) {
  const out = {};
  for (const r of records) (out[key(r)] ??= []).push(r);
  return out;
}

// One ACP conversation over the agent's standard input and output:
// initialize, a session, one prompt whose edit asks first.
function acp(run, bin, cwd, home) {
  // `run` waits for a program to end, so the client is a small program of
  // its own that starts the agent, talks to it, and prints what it heard.
  const client = `import { spawn } from "node:child_process";
import rl from "node:readline";
const [bin, cwd] = process.argv.slice(2);
const p = spawn(bin, ["agent", "--no-leader", "stdio"], { cwd, stdio: ["pipe", "pipe", "ignore"] });
const waits = new Map(), asked = [];
let n = 0;
const send = (m) => p.stdin.write(JSON.stringify({ jsonrpc: "2.0", ...m }) + "\\n");
const call = (method, params) => new Promise((r) => { waits.set(++n, r); send({ id: n, method, params }); });
rl.createInterface({ input: p.stdout }).on("line", (l) => {
  const m = JSON.parse(l);
  if (m.method && m.id !== undefined) {
    if (m.method !== "session/request_permission") return send({ id: m.id, error: { code: -32601, message: "not offered" } });
    asked.push(m.params);
    send({ id: m.id, result: { outcome: { outcome: "selected", optionId: m.params.options.find((o) => o.kind === "allow_once").optionId } } });
  } else waits.get(m.id)?.(m.result ?? m.error);
});
const init = await call("initialize", { protocolVersion: 1, clientCapabilities: {}, clientInfo: { name: "xenonet", version: "1" } });
const { sessionId } = await call("session/new", { cwd, mcpServers: [] });
const end = await call("session/prompt", { sessionId, prompt: [{ type: "text", text: 'CALL search_replace {"file_path":"a.txt","old_string":"hello","new_string":"again"}' }] });
const list = await call("session/list", { cwd });
console.log(JSON.stringify({ init, end, asked, list }));
p.stdin.end();
setTimeout(() => (p.kill(), process.exit()), 1500);
`;
  const file = path.join(home, "acp-client.mjs");
  fs.writeFileSync(file, client);
  return run(process.execPath, [file, bin, cwd], { cwd, home, clean: true, timeout: 60_000 });
}

export async function probe({ dir, versions, run }) {
  const version = versions[PACKAGE] ?? "latest";
  const home = path.join(dir, "home");
  const grok = path.join(home, ".grok");
  const work = path.join(dir, "work");
  const helpers = path.join(dir, "helpers");
  for (const d of [path.join(grok, "hooks"), work, helpers]) fs.mkdirSync(d, { recursive: true });
  const installed = await run("npm", ["install", "--prefix", dir, "--no-audit", "--no-fund", `${PACKAGE}@${version}`], { cwd: dir, timeout: 110_000 });
  if (installed.code !== 0) throw new Error(`npm install failed: ${installed.stderr.slice(-400)}`);
  const bin = path.join(dir, "node_modules", PACKAGE, "bin", "grok");
  const at = (name) => path.join(helpers, name);
  fs.writeFileSync(at("hook.mjs"), HOOK);
  fs.writeFileSync(at("mcp.mjs"), MCP);
  fs.writeFileSync(path.join(work, "a.txt"), "hi\n");
  const server = await model();
  const node = JSON.stringify(process.execPath);
  // As XenoNet's connect writes them (adapters/grok-build/src/connect).
  fs.writeFileSync(
    path.join(grok, "config.toml"),
    `[models]\ndefault = "mock"\n\n[model.mock]\nmodel = "mock"\nbase_url = "http://127.0.0.1:${server.address().port}/v1"\napi_key = "made-up"\napi_backend = "chat_completions"\ncontext_window = 100000\n\n[mcp_servers.xenonet]\ncommand = ${node}\nargs = [${JSON.stringify(at("mcp.mjs"))}, ${JSON.stringify(at("mcp.json"))}]\n\n[mcp_servers.xenonet.env]\nXENONET_PORT = "47840"\n`,
  );
  const command = `'${process.execPath}' '${at("hook.mjs")}' '${at("hooks.jsonl")}'`;
  const hooks = Object.fromEntries(recorded.map(([event, matcher]) => [event, [{ ...(matcher ? { matcher } : {}), hooks: [{ type: "command", command, timeout: 10 }] }]]));
  fs.writeFileSync(path.join(grok, "hooks", "xenonet.json"), JSON.stringify({ hooks }));
  const go = (args) => run(bin, args, { cwd: work, home, clean: true, timeout: 60_000 });
  try {
    const help = (await go(["--help"])).stdout;
    const agentHelp = (await go(["agent", "--help"])).stdout;
    const values = (flag) => help.match(new RegExp(`${flag} <[^\\[]*?\\[(?:default: \\w+\\] \\[)?possible values: ([^\\]]+)\\]`))?.[1].split(", ").sort() ?? null;
    const inspected = JSON.parse((await go(["inspect", "--json"])).stdout);
    const prompt = (name, text) => (fs.writeFileSync(at(name), text), at(name));
    const calls = [
      'CALL use_tool {"tool_name":"xenonet__send","tool_input":{"to":"x"}}',
      'CALL search_replace {"file_path":"a.txt","old_string":"hi","new_string":"hello"}',
      'CALL spawn_subagent {"prompt":"SAY hi","description":"Say hi","subagent_type":"explore","run_in_background":false}',
    ];
    const id = "0190d3e0-0000-7000-8000-000000000001";
    const main = await go(["--prompt-file", prompt("one.txt", calls.join("\n")), "-s", id, "--output-format", "streaming-messages-json", "--always-approve"]);
    if (main.code !== 0) throw new Error(`the run failed: ${main.stderr.slice(-400)}`);
    const resumed = await go(["-r", id, "--output-format", "streaming-messages-json", "--prompt-file", prompt("two.txt", "SAY again")]);
    // An edit nobody can be asked about, in a run of its own.
    const denied = await go(["--prompt-file", prompt("three.txt", calls[1].replace('"hi"', '"hello"')), "-s", id.replace(/1$/, "2"), "--output-format", "streaming-messages-json", "--permission-mode", "default"]);
    const heard = lines(at("hooks.jsonl"));
    const talk = JSON.parse((await acp(run, bin, work, home)).stdout.trim().split("\n").at(-1));
    const printed = [main, resumed, denied].flatMap((r) => r.stdout.split("\n").filter((l) => l.startsWith("{")).map((l) => JSON.parse(l)));

    const root = path.join(grok, "sessions");
    const group = fs.readdirSync(root, { withFileTypes: true }).find((e) => e.isDirectory()).name;
    const folder = path.join(root, group);
    const one = path.join(folder, id);
    const read = (...p) => JSON.parse(fs.readFileSync(path.join(...p), "utf8"));
    const sub = fs.readdirSync(path.join(one, "subagents"))[0];
    const meta = read(one, "subagents", sub, "meta.json");
    const usage = read(one, "usage.json");
    const updates = lines(path.join(one, "updates.jsonl"));
    const child = heard.filter((h) => h.sessionId === meta.child_session_id);
    return {
      files: {
        "contract/cli.json": {
          flags: Object.fromEntries(["--allow", "--always-approve", "--fork-session", "--output-format", "--permission-mode", "--prompt-file", "--resume", "--session-id"].map((f) => [f, help.includes(f)])),
          outputFormats: values("--output-format"),
          permissionModes: values("--permission-mode"),
          agent: { stdio: /^\s+stdio\s/m.test(agentHelp), "--no-leader": agentHelp.includes("--no-leader") },
        },
        "contract/connect.json": {
          hooks: inspected.hooks.map((h) => ({ event: h.event, matcher: h.matcher, waitsForFolderTrust: h.waitsForFolderTrust ?? false })).sort((a, b) => (a.event < b.event ? -1 : 1)),
          mcpServers: inspected.mcpServers.map((s) => ({ name: s.name, transport: s.transport, source: s.source.type })),
          mcpEnvironment: read(at("mcp.json")),
        },
        "contract/hooks.json": sorted(Object.fromEntries(Object.entries(by(heard, (h) => h.hook_event_name)).map(([event, all]) => [event, fields(all)]))),
        "contract/run-output.json": {
          lines: sorted(Object.fromEntries(Object.entries(by(printed, (l) => (l.type === "result" ? `result ${l.subtype}` : l.type))).map(([type, all]) => [type, fields(all)]))),
          mcpTool: printed.flatMap((l) => l.message?.content ?? []).filter((b) => b.type === "tool_use" && b.name === "use_tool").map((b) => b.input.tool_name),
          resumedSameSession: resumed.stdout.includes(`"session_id":"${id}"`),
          denied: printed.flatMap((l) => l.message?.content ?? []).filter((b) => b.type === "tool_result" && b.is_error).map((b) => b.content.match(/User cancelled[^"\\]*/)?.[0] ?? "?"),
        },
        "contract/session.json": {
          folder: { groupIsUrlEncodedFolder: decodeURIComponent(group) === fs.realpathSync(work), files: ["signals.json", "summary.json", "updates.jsonl", "usage.json"].filter((f) => fs.existsSync(path.join(one, f))) },
          line: fields(updates),
          updates: sorted(Object.fromEntries(Object.entries(by(updates, (u) => `${u.method} ${u.params.update.sessionUpdate}`)).map(([k, all]) => [k, fields(all.map((u) => u.params.update))]))),
          chunkMeta: fields(updates.filter((u) => u.params.update.sessionUpdate === "agent_message_chunk").map((u) => u.params._meta)),
          tools: [...new Set(updates.filter((u) => u.params.update.sessionUpdate === "tool_call").map((u) => JSON.stringify({ title: u.params.update.title, name: u.params.update._meta["x.ai/tool"].name, namespace: u.params.update._meta["x.ai/tool"].namespace })))].sort().map((t) => JSON.parse(t)),
          stopReasons: [...new Set(updates.filter((u) => u.params.update.sessionUpdate === "turn_completed").map((u) => u.params.update.stop_reason))].sort(),
          summary: fields([read(one, "summary.json")], 2),
          usageSession: fields([usage.session]),
          usageTurn: fields(usage.turns),
          signals: fields([{ contextTokensUsed: undefined, ...Object.fromEntries(Object.entries(read(one, "signals.json")).filter(([k]) => k.startsWith("context"))) }]),
        },
        "contract/subagent.json": {
          meta: fields([meta]),
          summaryKind: read(folder, meta.child_session_id, "summary.json").session_kind,
          summaryNamesParent: "parent_session_id" in read(folder, meta.child_session_id, "summary.json"),
          parentTurnCountsIt: usage.turns[0].modelCalls > calls.length + 1,
          hookEventsUnderItsOwnId: [...new Set(child.map((h) => h.hook_event_name))].sort(),
          allNameItsType: child.length > 0 && child.every((h) => h.subagentType === "explore"),
        },
        "contract/acp.json": {
          protocolVersion: talk.init.protocolVersion,
          loadSession: talk.init.agentCapabilities.loadSession,
          sessionCapabilities: Object.keys(talk.init.agentCapabilities.sessionCapabilities ?? {}).sort(),
          authMethods: talk.init.authMethods.map((m) => m.id).sort(),
          stopReason: talk.end.stopReason,
          permission: talk.asked.map((a) => ({ tool: a.toolCall.kind, options: a.options.map((o) => `${o.optionId}: ${o.kind}`) })),
          list: fields(talk.list.sessions),
        },
      },
      notes: [`grok ${version}: ${heard.length} hook events, ${updates.length} updates, ${printed.length} lines printed`],
    };
  } finally {
    server.close();
    server.closeAllConnections?.();
  }
}
