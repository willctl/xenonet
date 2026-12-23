// A made-up MCP server on the official TypeScript SDK (v2), for run.mjs:
//   node server.mjs <packages dir> stdio|http <serve|reject> [port]
// `reject` turns the 2025 handshake off, as a server may.
import http from "node:http";
import { createRequire } from "node:module";
import path from "node:path";

const [dir, how, legacy, port] = process.argv.slice(2);
const load = createRequire(path.join(dir, "package.json"));
const { McpServer, createMcpHandler } = load("@modelcontextprotocol/server");
const { serveStdio } = load("@modelcontextprotocol/server/stdio");
const z = load("zod");

const make = () => {
  const s = new McpServer({ name: "fixture-ts", version: "1.0.0" }, { instructions: "Made up." });
  s.registerTool("add", { description: "Adds", inputSchema: z.object({ a: z.number() }) }, async () => ({ content: [] }));
  return s;
};

if (how === "stdio") serveStdio(make, { legacy });
else {
  const handler = createMcpHandler(make, { legacy: legacy === "serve" ? "stateless" : legacy });
  http.createServer(async (req, res) => {
    const chunks = [];
    for await (const c of req) chunks.push(c);
    const answer = await handler.fetch(new Request(`http://127.0.0.1:${port}${req.url}`, { method: req.method, headers: req.headers, body: chunks.length ? Buffer.concat(chunks) : undefined }));
    res.writeHead(answer.status, Object.fromEntries(answer.headers));
    if (answer.body) for await (const c of answer.body) res.write(c);
    res.end();
  }).listen(Number(port), "127.0.0.1");
}
