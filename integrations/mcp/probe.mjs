// What XenoNet depends on in the Model Context Protocol, from the
// specification's own schema at the release's tag: the revision with the
// last handshake, and the one after it with none.
const SPEC = "modelcontextprotocol/modelcontextprotocol";
const HANDSHAKE = "2025-11-25";

// The messages XenoNet's servers answer and its catalog sends, and the
// results on either side of them.
const METHODS = ["initialize", "notifications/cancelled", "notifications/initialized", "ping", "resources/list", "resources/templates/list", "server/discover", "subscriptions/listen", "tools/call", "tools/list"];
const TYPES = ["CallToolResult", "DiscoverResult", "Implementation", "InitializeResult", "ListResourceTemplatesResult", "ListResourcesResult", "ListToolsResult", "Resource", "ResourceTemplate", "ServerCapabilities", "TextContent", "Tool", "ToolAnnotations"];

const META = ["clientCapabilities", "clientInfo", "protocolVersion", "serverInfo", "subscriptionId"].map((k) => `io.modelcontextprotocol/${k}`);

const sorted = (keys) => [...keys].sort();

function of(schema) {
  const defs = schema.$defs ?? schema.definitions;
  const said = new Set(Object.values(defs).map((d) => d.properties?.method?.const).filter(Boolean));
  const text = JSON.stringify(schema);
  return {
    methods: METHODS.filter((m) => said.has(m)),
    types: Object.fromEntries(TYPES.filter((t) => defs[t]).map((t) => [t, { properties: sorted(Object.keys(defs[t].properties ?? {})), required: sorted(defs[t].required ?? []) }])),
    metaKeys: META.filter((k) => text.includes(k)),
    errorCodes: sorted(new Set(Object.values(defs).flatMap((d) => [d.properties?.code?.const, d.properties?.error?.properties?.code?.const, ...(d.properties?.error?.allOf ?? []).map((x) => x.properties?.code?.const)]).filter((c) => Number.isInteger(c)))),
  };
}

export async function probe({ versions, run }) {
  const tag = versions[SPEC];
  const files = {};
  for (const revision of new Set([HANDSHAKE, tag])) {
    const r = await run("curl", ["-fsSL", "--max-time", "60", `https://raw.githubusercontent.com/${SPEC}/${tag}/schema/${revision}/schema.json`]);
    if (r.code !== 0) throw new Error(`no schema for ${revision} at the tag ${tag}: ${r.stderr.trim()}`);
    files[revision] = of(JSON.parse(r.stdout));
  }
  return { files: { "contract/protocol.json": { latest: tag, revisions: files } }, notes: [] };
}
