// The official TypeScript SDKs' clients against one of XenoNet's servers,
// for run.mjs: node client.mjs <packages dir> v1|v2 <spec as JSON>; prints
// what it saw as JSON.
import { createRequire } from "node:module";
import path from "node:path";

const [dir, sdk, said] = process.argv.slice(2);
const spec = JSON.parse(said);
const load = createRequire(path.join(dir, "package.json"));
const v1 = sdk === "v1";
const { Client } = load(v1 ? "@modelcontextprotocol/sdk/client/index.js" : "@modelcontextprotocol/client");
const { StdioClientTransport } = load(v1 ? "@modelcontextprotocol/sdk/client/stdio.js" : "@modelcontextprotocol/client/stdio");
const { StreamableHTTPClientTransport } = load(v1 ? "@modelcontextprotocol/sdk/client/streamableHttp.js" : "@modelcontextprotocol/client");

const transport = spec.url ? new StreamableHTTPClientTransport(new URL(spec.url), { requestInit: { headers: spec.headers } }) : new StdioClientTransport({ command: spec.command, args: spec.args, env: spec.env });
const mode = spec.mode === "legacy" || spec.mode === "auto" ? spec.mode : { pin: spec.mode };
const client = new Client({ name: "xenonet-interop", version: "1" }, v1 ? {} : { versionNegotiation: { mode } });
// The first SDK tells its transport the revision agreed on, and no one else.
let agreed;
if (v1) {
  const tell = transport.setProtocolVersion?.bind(transport);
  transport.setProtocolVersion = (v) => { agreed = v; tell?.(v); };
}
await client.connect(transport);
const { tools } = await client.listTools();
const out = { version: v1 ? agreed : client.getNegotiatedProtocolVersion(), tools: tools.length };
const call = await client.callTool({ name: spec.tool, arguments: spec.arguments });
out.call = { error: !!call.isError, text: !!call.content?.[0]?.text, structured: call.structuredContent !== undefined };
const bad = await client.callTool({ name: spec.tool, arguments: spec.wrong });
out.wrongArguments = bad.isError ? "tool error" : "accepted";
out.noSuchTool = await client.callTool({ name: "no_such_tool", arguments: {} }).then((r) => (r.isError ? "tool error" : "accepted"), (e) => e.code);
console.log(JSON.stringify(out));
await client.close();
