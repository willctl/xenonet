// XenoNet's MCP servers against the official SDKs' clients, and its catalog
// against their servers, for real: a made-up server or no XenoNet at all, so
// nothing of this computer's is read. Run it when rmcp, an SDK or the spec
// moves, with the binaries built first:
//
//   npm run cargo -- build -p xenonet-cli
//   npm run cargo -- build -p xenonet-mcp-catalog --example discover
//   node integrations/mcp/interop/run.mjs <packages dir> [--write]
//
// <packages dir> holds the SDKs, at the versions integration.json has (it
// installs what isn't there: npm and a Python virtual environment).
// XENONET_BIN and DISCOVER_BIN name the binaries when they're elsewhere, and
// GATEWAY_URL with GATEWAY_TOKEN adds the actor gateway's side. --write keeps
// the answers in ../interop.json.
import { execFile, spawn } from "node:child_process";
import fs from "node:fs";
import net from "node:net";
import path from "node:path";
import { fileURLToPath } from "node:url";

const here = path.dirname(fileURLToPath(import.meta.url));
const root = path.resolve(here, "..", "..", "..");
const dir = process.argv[2] && path.resolve(process.argv[2]);
if (!dir) throw new Error("say where the SDKs go: run.mjs <packages dir>");
const record = JSON.parse(fs.readFileSync(path.join(here, "..", "integration.json"), "utf8"));
const versions = Object.fromEntries(record.upstream.map((u) => [u.name, u.verified]));
const xenonet = process.env.XENONET_BIN ?? path.join(root, "target", "debug", "xenonet");
const discover = process.env.DISCOVER_BIN ?? path.join(root, "target", "debug", "examples", "discover");
const python = path.join(dir, "py", process.platform === "win32" ? "Scripts/python.exe" : "bin/python");

// What a program printed last, as JSON, or why not.
const run = (cmd, args, env) => new Promise((resolve) => {
  execFile(cmd, args, { timeout: 60_000, env: { PATH: process.env.PATH, HOME: dir, ...env } }, (e, out, err) => {
    try { resolve(JSON.parse(out.trim().split("\n").pop())); } catch { resolve({ failed: (err || e?.message || "").trim().split("\n").pop().slice(0, 300) }); }
  });
});
const install = (cmd, args) => new Promise((ok, no) => execFile(cmd, args, { cwd: dir, timeout: 300_000 }, (e) => (e ? no(e) : ok())));

fs.mkdirSync(dir, { recursive: true });
if (!fs.existsSync(path.join(dir, "package.json"))) fs.writeFileSync(path.join(dir, "package.json"), '{"private":true}\n');
const npm = ["@modelcontextprotocol/sdk", "@modelcontextprotocol/client", "@modelcontextprotocol/server", "@modelcontextprotocol/server-everything"];
const have = (p) => { try { return JSON.parse(fs.readFileSync(path.join(dir, "node_modules", p, "package.json"), "utf8")).version; } catch { return null; } };
if (npm.some((p) => have(p) !== versions[p])) await install("npm", ["install", "--no-audit", "--no-fund", ...npm.map((p) => `${p}@${versions[p]}`), "zod@4"]);
if (!fs.existsSync(python)) await install("python3", ["-m", "venv", path.join(dir, "py")]);
await install(python, ["-m", "pip", "install", "-q", `mcp==${versions.mcp}`]);

// ---------- the SDKs' clients, and XenoNet's servers ----------

const runtime = fs.mkdtempSync(path.join(dir, "runtime-"));
const stdio = (args, env = {}) => ({ command: xenonet, args: ["mcp", ...args], env: { PATH: process.env.PATH, HOME: runtime, XENONET_RUNTIME_DIR: runtime, XENONET_PORT: "9", ...env } });
const servers = {
  // With no XenoNet to reach, a call's answer is a tool error that says so.
  "xenonet mcp": { ...stdio([], { CLAUDE_CODE_SESSION_ID: "made-up", XENONET_CHANNEL: "0" }), tool: "peers", arguments: {}, wrong: { scope: 7 } },
  "xenonet mcp assistant": { ...stdio(["assistant", "--fixture"]), tool: "xenonet_status", arguments: {}, wrong: { extra: 1 } },
};
if (process.env.GATEWAY_URL) servers["the actor gateway"] = { url: process.env.GATEWAY_URL, headers: { Authorization: `Bearer ${process.env.GATEWAY_TOKEN}` }, tool: "peers", arguments: {}, wrong: { scope: 7 } };

const clients = {};
for (const [name, spec] of Object.entries(servers)) {
  const node = (sdk, mode) => run(process.execPath, [path.join(here, "client.mjs"), dir, sdk, JSON.stringify({ ...spec, mode })]);
  const py = (mode) => run(python, [path.join(here, "client.py"), JSON.stringify({ ...spec, mode })]);
  clients[name] = {
    "@modelcontextprotocol/sdk": await node("v1", "legacy"),
    "@modelcontextprotocol/client, legacy": await node("v2", "legacy"),
    "@modelcontextprotocol/client, auto": await node("v2", "auto"),
    "@modelcontextprotocol/client, 2026-07-28": await node("v2", "2026-07-28"),
    "mcp (Python), legacy": await py("legacy"),
    "mcp (Python), auto": await py("auto"),
    "mcp (Python), 2026-07-28": await py("2026-07-28"),
  };
}
fs.rmSync(runtime, { recursive: true, force: true });

// ---------- XenoNet's catalog, and the SDKs' servers ----------

const free = () => new Promise((r) => { const s = net.createServer().listen(0, "127.0.0.1", () => { const { port } = s.address(); s.close(() => r(port)); }); });
const listening = async (port) => {
  for (let i = 0; i < 150; i++) {
    if (await new Promise((r) => { const s = net.connect(port, "127.0.0.1", () => { s.destroy(); r(true); }).on("error", () => r(false)); })) return;
    await new Promise((r) => setTimeout(r, 100));
  }
  throw new Error(`nothing listens on ${port}`);
};
const everything = path.join(dir, "node_modules", "@modelcontextprotocol", "server-everything", "dist", "index.js");
const [ts, py] = [path.join(here, "server.mjs"), path.join(here, "server.py")];
const catalog = {};
const summary = (r) => (r.serverInfo ? { server: r.serverInfo.name, tools: r.tools.length, resources: r.resources.length, templates: r.resourceTemplates.length, instructions: !!r.instructions } : r);
const list = async (name, spec) => { catalog[name] = summary(await run(discover, [JSON.stringify(spec)])); };
const overHttp = async (name, cmd, args) => {
  const port = await free();
  const child = spawn(cmd, args(port), { stdio: "ignore", env: { PATH: process.env.PATH, HOME: dir, PORT: String(port) } });
  try { await listening(port); await list(name, { url: `http://127.0.0.1:${port}/mcp` }); } finally { child.kill(); }
};
await list("server-everything, stdio", { command: process.execPath, args: [everything, "stdio"] });
await overHttp("server-everything, HTTP", process.execPath, () => [everything, "streamableHttp"]);
await list("@modelcontextprotocol/server, stdio", { command: process.execPath, args: [ts, dir, "stdio", "serve"] });
await list("@modelcontextprotocol/server with no handshake, stdio", { command: process.execPath, args: [ts, dir, "stdio", "reject"] });
await overHttp("@modelcontextprotocol/server, HTTP", process.execPath, (p) => [ts, dir, "http", "serve", String(p)]);
await overHttp("@modelcontextprotocol/server with no handshake, HTTP", process.execPath, (p) => [ts, dir, "http", "reject", String(p)]);
await list("mcp (Python), stdio", { command: python, args: [py, "stdio"] });
await overHttp("mcp (Python), HTTP as events", python, (p) => [py, "sse", String(p)]);
await overHttp("mcp (Python), HTTP as JSON", python, (p) => [py, "json", String(p)]);

const answer = `${JSON.stringify({ versions, clients, catalog }, null, 2)}\n`;
process.stdout.write(answer);
if (process.argv.includes("--write")) fs.writeFileSync(path.join(here, "..", "interop.json"), answer);
