// Reads the part of ACP v1 that XenoNet's client (adapters/acp) speaks out of
// the schema the protocol's own npm SDK ships: the methods, what the messages
// it sends and answers need, and the kinds it sorts. It runs no agent: what
// the real ones do is contract/agents.json, recorded with
// `cargo run -p xenonet-acp --example probe` (integration.json's notes).
import { readFileSync } from "node:fs";
import { join } from "node:path";

const SDK = "@agentclientprotocol/sdk";

// The messages the client sends or answers, whose fields the snapshot keeps.
const MESSAGES = [
  "InitializeRequest",
  "InitializeResponse",
  "NewSessionRequest",
  "NewSessionResponse",
  "LoadSessionRequest",
  "LoadSessionResponse",
  "PromptRequest",
  "PromptResponse",
  "CancelNotification",
  "CancelRequestNotification",
  "SessionNotification",
  "RequestPermissionRequest",
  "RequestPermissionResponse",
  "SelectedPermissionOutcome",
  "PermissionOption",
  "ToolCall",
  "ToolCallUpdate",
  "McpServerStdio",
  "ClientCapabilities",
  "AgentCapabilities",
];

export function contract(schema) {
  const defs = schema.$defs;
  const of = (name) => {
    if (!defs[name]) throw new Error(`the ACP schema has no ${name} any more`);
    return defs[name];
  };
  // A union's members, by the constant that names each: the value itself, or
  // the property that tells them apart.
  const kinds = (name, key) => {
    const d = of(name);
    const all = (d.oneOf ?? d.anyOf).map((v) => (key ? v.properties?.[key]?.const : v.const));
    return all.filter((v) => v !== undefined).sort((a, b) => (a < b ? -1 : 1));
  };
  const methods = { agent: new Set(), client: new Set(), protocol: new Set() };
  for (const d of Object.values(defs)) if (d["x-method"]) methods[d["x-side"]].add(d["x-method"]);
  const messages = {};
  for (const name of [...MESSAGES].sort()) {
    const d = of(name);
    const required = [...(d.required ?? [])].sort();
    const optional = Object.keys(d.properties ?? {}).filter((k) => k !== "_meta" && !required.includes(k));
    messages[name] = { required, optional: optional.sort() };
  }
  return {
    methods: Object.fromEntries(Object.entries(methods).map(([side, all]) => [side, [...all].sort()])),
    messages,
    sessionUpdates: kinds("SessionUpdate", "sessionUpdate"),
    toolKinds: kinds("ToolKind"),
    permissionOptions: kinds("PermissionOptionKind"),
    permissionOutcomes: kinds("RequestPermissionOutcome", "outcome"),
    stopReasons: kinds("StopReason"),
    errorCodes: Object.fromEntries(of("ErrorCode").anyOf.filter((c) => c.const !== undefined).map((c) => [c.title, c.const]).sort((a, b) => a[1] - b[1])),
  };
}

export async function probe({ dir, versions, run }) {
  const version = versions[SDK];
  const got = await run("npm", ["install", "--no-audit", "--no-fund", "--ignore-scripts", "--prefix", dir, `${SDK}@${version}`], { cwd: dir });
  if (got.code !== 0) throw new Error(`npm couldn't install ${SDK}@${version}: ${got.stderr.trim().slice(-400)}`);
  const at = join(dir, "node_modules", SDK, "schema", "v1");
  const schema = JSON.parse(readFileSync(join(at, "schema.json"), "utf8"));
  return { files: { "contract/protocol.json": contract(schema) }, notes: [] };
}
