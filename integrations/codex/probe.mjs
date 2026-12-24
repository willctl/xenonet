// What XenoNet depends on of Codex, asked of the real command: the flags it
// passes, the settings a cell's run is held by, the app-server's methods and
// items from the schema it writes, and one headless run with a subagent,
// whose events, hooks, rollouts and state database are read back. A made-up
// Responses API on 127.0.0.1 stands in for the model, with a made-up key, so
// nothing signs in. The snapshots hold names and types, never values.
import fs from "node:fs";
import http from "node:http";
import path from "node:path";

const PACKAGE = "@openai/codex";
const { APPS } = await import(new URL("../../src/shared/apps.js", import.meta.url));
const app = APPS.find((a) => a.id === "codex");

// The flags XenoNet passes, by the command they go to (adapters/codex and
// the cell's wrapper, and the digest's own turns).
const FLAGS = {
  "": ["--add-dir", "--ask-for-approval", "--cd", "--model", "--no-daemon", "--sandbox"],
  exec: ["--cd", "--color", "--config", "--ephemeral", "--ignore-rules", "--ignore-user-config", "--json", "--sandbox", "--skip-git-repo-check", "--strict-config"],
  "exec resume": ["--config", "--ignore-rules", "--ignore-user-config", "--sandbox", "--skip-git-repo-check"],
  "mcp add": ["--env"],
  "mcp get": ["--json"],
  "mcp remove": [],
  "login status": [],
  "app-server": ["--listen"],
};
// The feature switches XenoNet sets or whose default it depends on.
const FEATURES = ["apps", "browser_use", "code_mode_host", "computer_use", "daemon_auto_start", "hooks", "image_generation", "multi_agent", "multi_agent_v2", "plugins", "shell_snapshot", "skill_mcp_dependency_install"];
const METHODS = ["initialize", "thread/items/list", "thread/list", "thread/name/set"];

const sorted = (o) => Object.fromEntries(Object.entries(o).sort(([a], [b]) => (a < b ? -1 : 1)));

// ---------- the app-server's schema ----------

// A type as one line: string|null, [Turn], {a: string, b?: number}.
function typeOf(s) {
  if (s === true || !s || !Object.keys(s).length) return "any";
  if (s.$ref) return s.$ref.split("/").pop();
  const many = s.anyOf ?? s.oneOf ?? s.allOf;
  if (many) return [...new Set(many.map(typeOf))].join("|");
  if (s.enum) return s.enum.map((v) => JSON.stringify(v)).join("|");
  const types = [s.type ?? "any"].flat();
  return types.map((t) => (t === "array" ? `[${typeOf(s.items)}]` : t === "integer" ? "number" : t)).join("|");
}
const fields = (s) => sorted(Object.fromEntries(Object.entries(s.properties ?? {}).map(([k, v]) => [s.required?.includes(k) ? k : `${k}?`, typeOf(v)])));
// A union's variants, by their type, or the words it may be.
const words = (s) => (s.oneOf ?? s.anyOf ?? [s]).flatMap((x) => x.enum ?? Object.keys(x.properties ?? {})).sort();

function appServer(out) {
  const read = (f) => JSON.parse(fs.readFileSync(path.join(out, f), "utf8"));
  const all = read("codex_app_server_protocol.v2.schemas.json").definitions;
  const requests = new Map(read("ClientRequest.json").oneOf.map((r) => [r.properties.method.enum[0], r.properties.params?.$ref?.split("/").pop()]));
  const items = {};
  for (const v of all.ThreadItem.oneOf) {
    const { type, ...rest } = v.properties ?? {};
    if (type) items[type.enum[0]] = fields({ properties: rest, required: v.required });
  }
  return {
    methods: Object.fromEntries(METHODS.map((m) => [m, requests.has(m) ? fields(all[requests.get(m)] ?? {}) : "gone"])),
    thread: fields(all.Thread),
    threadList: fields(all.ThreadListResponse),
    itemsList: fields(all.ThreadItemsListResponse),
    entry: fields(all.ThreadListEntry ?? {}),
    items: sorted(items),
    sourceKinds: words(all.ThreadSourceKind),
    sources: words(all.SessionSource),
    subAgentSources: words(all.SubAgentSource),
    statuses: all.ThreadStatus.oneOf.map((x) => x.properties.type.enum[0]).sort(),
    activeFlags: words(all.ThreadActiveFlag),
    hookEvents: words(all.HookEventName),
    serverRequests: read("ServerRequest.json").oneOf.map((r) => r.properties.method.enum[0]).sort(),
  };
}

// ---------- the model ----------

const PATCH = (lines) => ["*** Begin Patch", ...lines, "*** End Patch", ""].join("\n");
// What the model asks for in turn, for the prompt; a subagent's only answers.
const STEPS = [
  { type: "function_call", name: "exec_command", arguments: JSON.stringify({ cmd: "echo hello" }) },
  { type: "custom_tool_call", name: "apply_patch", input: PATCH(["*** Add File: made.txt", "+one"]) },
  { type: "custom_tool_call", name: "apply_patch", input: PATCH(["*** Update File: made.txt", "*** Move to: moved.txt", "@@", "-one", "+two"]) },
  { type: "function_call", name: "send", namespace: "mcp__xenonet", arguments: JSON.stringify({ to: "you" }) },
  { type: "function_call", name: "spawn_agent", namespace: "collaboration", arguments: JSON.stringify({ message: "Say hello", task_name: "helper" }) },
  { type: "function_call", name: "wait_agent", namespace: "collaboration", arguments: JSON.stringify({ timeout_ms: 10000 }) },
];

function model() {
  let n = 0;
  const server = http.createServer((req, res) => {
    let body = "";
    req.on("data", (d) => (body += d)).on("end", () => {
      let ask = {};
      try {
        ask = JSON.parse(body);
      } catch {}
      if (req.method !== "POST" || !req.url.endsWith("/responses")) return res.writeHead(404).end("{}");
      const input = ask.input ?? [];
      const child = input.some((x) => x.type === "agent_message" && x.recipient !== "/root");
      const step = child ? undefined : STEPS[input.filter((x) => /_call_output$/.test(x.type)).length];
      const id = `made_up_${++n}`;
      const items = [{ type: "reasoning", id: `rs_${n}`, summary: [{ type: "summary_text", text: "Thinking" }], encrypted_content: "made up" }];
      if (step) items.push({ ...step, id: `call_item_${n}`, call_id: `call_${n}` });
      else {
        if (!child) items.push({ type: "web_search_call", id: `ws_${n}`, status: "completed", action: { type: "search", query: "make", queries: ["make"] } });
        items.push({ type: "message", id: `msg_${n}`, role: "assistant", phase: "final_answer", content: [{ type: "output_text", text: "Done." }] });
      }
      const usage = { input_tokens: 1000, input_tokens_details: { cached_tokens: 600, cache_write_tokens: 50 }, output_tokens: 40, output_tokens_details: { reasoning_tokens: 10 }, total_tokens: 1040 };
      const limits = Object.fromEntries(
        [["primary", 300], ["secondary", 10080]].flatMap(([w, minutes]) => [[`x-codex-${w}-used-percent`, "12.5"], [`x-codex-${w}-window-minutes`, String(minutes)], [`x-codex-${w}-reset-at`, "4102444800"]]),
      );
      res.writeHead(200, { "content-type": "text/event-stream", ...limits });
      const say = (type, o) => res.write(`event: ${type}\ndata: ${JSON.stringify({ type, ...o })}\n\n`);
      say("response.created", { response: { id } });
      items.forEach((item, i) => {
        say("response.output_item.added", { output_index: i, item });
        say("response.output_item.done", { output_index: i, item });
      });
      say("response.completed", { response: { id, usage } });
      res.end();
    });
  });
  return new Promise((done) => server.listen(0, "127.0.0.1", () => done(server)));
}

const HOOK = `const fs = require("node:fs");
let b = "";
process.stdin.on("data", (d) => (b += d)).on("end", () => fs.appendFileSync(process.argv[2], b.trim() + "\\n"));
`;
const MCP = `const fs = require("node:fs");
const tool = { name: "send", description: "Send a message", inputSchema: { type: "object", properties: { to: { type: "string" } } }, annotations: { readOnlyHint: true } };
require("node:readline").createInterface({ input: process.stdin }).on("line", (l) => {
  const m = JSON.parse(l);
  if (m.id === undefined) return;
  if (m.method === "tools/call") fs.writeFileSync(process.argv[2], JSON.stringify(m.params._meta ?? {}));
  const result = {
    initialize: { protocolVersion: m.params?.protocolVersion, capabilities: { tools: {} }, serverInfo: { name: "made-up", version: "1" } },
    "tools/list": { tools: [tool] },
    "tools/call": { content: [{ type: "text", text: "sent" }] },
  }[m.method] ?? {};
  process.stdout.write(JSON.stringify({ jsonrpc: "2.0", id: m.id, result }) + "\\n");
});
`;

// ---------- shapes of what a run leaves ----------

const kindOf = (v) => (v === null ? "null" : Array.isArray(v) ? "array" : typeof v);
// The fields records of one kind have, each with the types seen.
function shapes(records) {
  const out = {};
  for (const [kind, o] of records) {
    const at = (out[kind] ??= {});
    for (const [k, v] of Object.entries(o)) (at[k] ??= new Set()).add(kindOf(v));
  }
  return sorted(Object.fromEntries(Object.entries(out).map(([kind, f]) => [kind, sorted(Object.fromEntries(Object.entries(f).map(([k, v]) => [k, [...v].sort().join("|")])))])));
}
const jsonl = (text) => text.split("\n").filter((l) => l.startsWith("{")).map((l) => JSON.parse(l));

function* rolloutKinds(line) {
  const p = line.payload ?? {};
  const kind = [line.type, p.type].filter(Boolean).join(" › ");
  if (p.item?.type) {
    const { item, ...rest } = p;
    yield [kind, rest];
    yield [`${kind} › ${item.type}`, item];
  } else yield [kind, p];
  if (p.type === "token_count") {
    if (p.info) {
      yield [`${kind} › info`, p.info];
      yield [`${kind} › info › last_token_usage`, p.info.last_token_usage];
    }
    if (p.rate_limits) {
      yield [`${kind} › rate_limits`, p.rate_limits];
      yield [`${kind} › rate_limits › primary`, p.rate_limits.primary];
    }
  }
}

function tree(dir) {
  return fs.readdirSync(dir, { recursive: true }).map(String).sort();
}

export async function probe({ dir, versions, run }) {
  if (!fs.existsSync(path.join(dir, "node_modules", PACKAGE))) {
    const installed = await run("npm", ["install", "--prefix", dir, "--no-audit", "--no-fund", "--ignore-scripts", `${PACKAGE}@${versions[PACKAGE]}`]);
    if (installed.code) throw new Error(`npm couldn't install ${PACKAGE}: ${installed.stderr.slice(-400)}`);
  }
  // The native program itself: npm's launcher starts it with no more than a
  // PATH, and answers a turn late.
  const vendored = tree(path.join(dir, "node_modules/@openai")).find((f) => /vendor[\\/][^\\/]+[\\/]bin[\\/]codex(\.exe)?$/.test(f));
  if (!vendored) throw new Error(`${PACKAGE} ${versions[PACKAGE]} has no program for this machine`);
  const bin = path.join(dir, "node_modules/@openai", vendored);
  const home = path.join(dir, "home");
  const codexHome = path.join(home, ".codex");
  const project = path.join(dir, "project");
  // Out of the system's temporary folder as Codex sees it, or it warns.
  const tmp = path.join(dir, "tmp");
  for (const d of [codexHome, project, tmp]) fs.mkdirSync(d, { recursive: true });
  const env = { CODEX_HOME: codexHome, TMPDIR: tmp, MADE_UP_KEY: "sk-made-up" };
  const codex = (args, more = {}) => run(bin, args, { clean: true, home, cwd: project, env, ...more });

  // The commands and their flags.
  const commands = {};
  for (const [command, flags] of Object.entries(FLAGS)) {
    const help = await codex([...command.split(" ").filter(Boolean), "--help"]);
    commands[command ? `codex ${command}` : "codex"] = help.code
      ? "gone"
      : Object.fromEntries(flags.map((f) => [f, new RegExp(`^\\s+(-\\w, )?${f}\\b`, "m").test(help.stdout)]));
  }
  const listed = (await codex(["features", "list"])).stdout.split("\n").map((l) => l.trim().split(/\s{2,}/));
  const features = Object.fromEntries(FEATURES.map((f) => [f, listed.find(([n]) => n === f)?.slice(1).join(", ") ?? "gone"]));
  await codex(["mcp", "add", "xenonet", "--env", "XENONET_PORT=47840", "--", "/made/up/xenonet", "mcp"]);
  const server = JSON.parse((await codex(["mcp", "get", "xenonet", "--json"])).stdout);
  await codex(["mcp", "remove", "xenonet"]);
  const status = await codex(["login", "status"]);

  const schema = path.join(dir, "schema");
  fs.mkdirSync(schema, { recursive: true });
  const made = await codex(["app-server", "generate-json-schema", "--experimental", "--out", schema]);
  if (made.code) throw new Error(`codex app-server wrote no schema: ${made.stderr.slice(-400)}`);

  // One headless run, with every hook event Codex has, in a folder outside
  // git, as XenoNet starts one.
  const protocol = appServer(schema);
  const at = (f) => path.join(dir, f);
  fs.writeFileSync(at("hook.cjs"), HOOK);
  fs.writeFileSync(at("mcp.cjs"), MCP);
  const command = [process.execPath, at("hook.cjs"), at("hooks.jsonl")].map((s) => JSON.stringify(s)).join(" ");
  const events = protocol.hookEvents.map((e) => e[0].toUpperCase() + e.slice(1));
  fs.writeFileSync(path.join(codexHome, "hooks.json"), JSON.stringify({ hooks: Object.fromEntries(events.map((e) => [e, [{ hooks: [{ type: "command", command, timeout: 3 }] }]])) }));
  const mock = await model();
  let ran;
  try {
    const text = JSON.stringify;
    fs.writeFileSync(
      path.join(codexHome, "config.toml"),
      `model = "gpt-5.5"
model_provider = "made-up"
approval_policy = "never"
[model_providers.made-up]
name = "Made up"
base_url = "http://127.0.0.1:${mock.address().port}/v1"
wire_api = "responses"
env_key = "MADE_UP_KEY"
[mcp_servers.xenonet]
command = ${text(process.execPath)}
args = [${text(at("mcp.cjs"))}, ${text(at("meta.json"))}]
[features]
multi_agent_v2 = true
`,
    );
    // No sandbox: the only commands are the ones written above, and a
    // machine that allows no user namespaces (a CI runner) has none to give.
    const args = ["exec", "--json", "--sandbox", "danger-full-access", "--skip-git-repo-check", "--dangerously-bypass-hook-trust", "-C", project, "-"];
    ran = await codex(args, { input: "Make a file\n", timeout: 60_000 });
  } finally {
    mock.closeAllConnections();
    mock.close();
  }
  if (ran.code) throw new Error(`the run failed: ${ran.stderr.slice(-400)}${ran.stdout.slice(-400)}`);
  const output = jsonl(ran.stdout).flatMap((e) => (e.item ? [[e.type, { ...e, item: {} }], [`${e.type} › ${e.item.type}`, e.item]] : [[e.type, e]]));
  const hooks = jsonl(fs.readFileSync(at("hooks.jsonl"), "utf8")).map((h) => [h.hook_event_name, h]);
  const rollouts = tree(path.join(codexHome, "sessions")).filter((f) => f.endsWith(".jsonl"));
  const lines = rollouts.flatMap((f) => jsonl(fs.readFileSync(path.join(codexHome, "sessions", f), "utf8")));
  const meta = JSON.parse(fs.readFileSync(at("meta.json"), "utf8"));

  const { DatabaseSync } = await import("node:sqlite");
  const databases = fs.readdirSync(codexHome).filter((f) => /^state_\d+\.sqlite$/.test(f)).sort();
  const state = Object.fromEntries(
    databases.map((f) => {
      const db = new DatabaseSync(path.join(codexHome, f), { readOnly: true });
      const columns = (t) => db.prepare(`pragma table_info(${t})`).all().map((c) => c.name).sort();
      const tables = Object.fromEntries(["project_roots", "projects"].map((t) => [t, columns(t)]));
      db.close();
      return [f, tables];
    }),
  );

  return {
    files: {
      "contract/cli.json": { commands, features, mcpGet: { fields: Object.keys(server).sort(), transport: Object.keys(server.transport ?? {}).sort() }, signedOut: `${status.stdout}${status.stderr}`.trim().split("\n").pop() },
      "contract/app-server.json": protocol,
      "contract/run.json": { output: shapes(output), rolloutName: rollouts[0]?.replaceAll("\\", "/").replace(/\d/g, "0").replace(/[0-9a-f]{8}(-[0-9a-f]{4}){3}-[0-9a-f]{12}/g, "<thread>") },
      "contract/hooks.json": { connected: app.connect.events.map(([e]) => e).sort(), fields: shapes(hooks), mcpMeta: Object.keys(meta).sort(), mcpTurn: Object.keys(meta["x-codex-turn-metadata"] ?? {}).filter((k) => /_id$/.test(k)).sort() },
      "contract/rollout.json": shapes(lines.flatMap((l) => [...rolloutKinds(l)])),
      "contract/state-db.json": state,
    },
    notes: [],
  };
}
