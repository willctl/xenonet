// OpenCode, installed from npm and asked what it is: `opencode generate`
// writes its server's OpenAPI document (the one the server gives at /doc)
// and `opencode db` queries the database it makes in an empty home. Neither
// needs an account, a model or a server. The plugin hooks are read from the
// types of @opencode-ai/plugin, which is released with it.
import { readFile } from "node:fs/promises";
import path from "node:path";

// What XenoNet asks a server, in crates/xenonet-engine/src/delivery/opencode.rs:
// the status that says yes, and the fields it reads or sends.
const ROUTES = {
  "GET /global/health": [200, ["healthy"]],
  "GET /path": [200, ["directory"]],
  "GET /session/status": [200, ["*"]],
  "GET /session/{sessionID}": [200, ["directory", "time", "title"]],
  "POST /session/{sessionID}/prompt_async": [204, []],
};
// The bus events XenoNet's plugin reads (scripts/demo/opencode-plugin.js).
const EVENTS = ["message.updated", "permission.asked", "permission.replied", "question.asked", "question.rejected", "question.replied", "session.idle", "session.status"];
// The tables and columns its reader reads (adapters/opencode/src/reader.rs):
// OpenCode 1.x's, and the names of a database from OpenCode 2.
const SESSION = ["cost", "directory", "id", "model", "parent_id", "time_archived", "time_created", "time_updated", "title", "tokens_cache_read", "tokens_cache_write", "tokens_input", "tokens_output", "tokens_reasoning", "version"];
const PART = ["data", "session_id", "time_created"];
const TABLES = { session: SESSION, part: PART, session_v2: SESSION, session_part: PART };
const HOOKS = ["event", "tool.execute.after"];

const sorted = (o) => Object.fromEntries(Object.entries(o).sort(([a], [b]) => (a < b ? -1 : 1)));

// A schema as its fields: { name: "string" }, "?" after an optional one's
// name, and the shape itself where it nests, `depth` levels down.
function shape(doc, schema, depth) {
  const s = schema?.$ref ? doc.components.schemas[schema.$ref.split("/").pop()] : schema;
  if (!s) return "gone";
  if (s.enum) return s.enum.join(" | ");
  const any = s.anyOf ?? s.oneOf;
  if (any) {
    const all = any.map((x) => shape(doc, x, depth));
    return all.every((x) => typeof x === "string") ? [...new Set(all)].sort().join(" | ") : all;
  }
  if (s.properties && depth > 0) return sorted(Object.fromEntries(Object.entries(s.properties).map(([k, v]) => [s.required?.includes(k) ? k : `${k}?`, shape(doc, v, depth - 1)])));
  if (s.type === "array") return depth > 0 ? [shape(doc, s.items, depth - 1)] : "array";
  if (s.additionalProperties?.$ref && depth > 0) return { "*": shape(doc, s.additionalProperties, depth - 1) };
  return Array.isArray(s.type) ? s.type.join(" | ") : (s.type ?? "any");
}

// Only the named fields, an optional one with its "?".
const pick = (fields, names) => Object.fromEntries(names.map((n) => (fields[`${n}?`] ? [`${n}?`, fields[`${n}?`]] : [n, fields[n] ?? "gone"])));

function server(doc) {
  const routes = {};
  for (const [route, [ok, read]] of Object.entries(ROUTES)) {
    const [method, at] = route.split(" ");
    const op = doc.paths[at]?.[method.toLowerCase()];
    if (!op) {
      routes[route] = "gone";
      continue;
    }
    const body = op.requestBody?.content?.["application/json"]?.schema;
    const answer = op.responses[ok];
    const json = answer?.content?.["application/json"]?.schema;
    routes[route] = {
      query: (op.parameters ?? []).filter((p) => p.in === "query").map((p) => p.name).sort(),
      ...(body && { body: { parts: shape(doc, body, 1).parts ?? "gone", required: body.required ?? [] } }),
      ok: answer ? ok : "gone",
      ...(json && { answer: pick(shape(doc, json, 2), read) }),
    };
  }
  return { openapi: doc.openapi, routes, textPart: pick(shape(doc, { $ref: "#/components/schemas/TextPartInput" }, 1), ["text", "type"]) };
}

function events(doc) {
  const of = {};
  for (const s of Object.values(doc.components.schemas)) {
    const type = s.properties?.type?.enum;
    if (type?.length === 1 && EVENTS.includes(type[0]) && s.properties.properties) of[type[0]] = shape(doc, s.properties.properties, 3);
  }
  // Only a finished assistant message is read, so only its shape counts.
  const m = shape(doc, { $ref: "#/components/schemas/AssistantMessage" }, 3);
  const { id, sessionID, role, cost, tokens, providerID, modelID, time } = m;
  if (of["message.updated"]) of["message.updated"] = { sessionID: of["message.updated"].sessionID, info: { id, sessionID, role, cost, tokens, providerID, modelID, time } };
  return Object.fromEntries(EVENTS.map((e) => [e, of[e] ?? "gone"]));
}

export async function probe({ dir, versions, run }) {
  const version = versions["opencode-ai"] ?? "latest";
  const got = await run("npm", ["install", "--prefix", dir, "--no-audit", "--no-fund", `opencode-ai@${version}`, `@opencode-ai/plugin@${versions["@opencode-ai/plugin"] ?? version}`], { timeout: 110_000 });
  if (got.code !== 0) throw new Error(`npm couldn't install opencode-ai@${version}: ${got.stderr.slice(-400)}`);
  const pkg = path.join(dir, "node_modules", "opencode-ai");
  const { bin } = JSON.parse(await readFile(path.join(pkg, "package.json"), "utf8"));
  const cwd = path.join(dir, "node_modules");
  const opencode = async (...args) => {
    const r = await run(path.join(pkg, bin.opencode), args, { cwd, clean: true, env: { OPENCODE_DISABLE_MODELS_FETCH: "1", OPENCODE_DISABLE_AUTOUPDATE: "1" }, timeout: 60_000 });
    if (r.code !== 0) throw new Error(`opencode ${args[0]} failed: ${r.stderr.slice(-400)}`);
    return r.stdout;
  };
  const doc = JSON.parse(await opencode("generate"));
  const tables = {};
  for (const [t, read] of Object.entries(TABLES)) {
    const cols = JSON.parse((await opencode("db", `PRAGMA table_info(${t})`, "--format", "json")) || "[]");
    const of = Object.fromEntries(cols.map((c) => [c.name, `${c.type.toLowerCase()}${c.notnull ? " not null" : ""}`]));
    tables[t] = cols.length ? pick(of, read) : null;
  }
  const file = (await opencode("db", "path")).trim();
  const types = await readFile(path.join(dir, "node_modules", "@opencode-ai", "plugin", "dist", "index.d.ts"), "utf8");
  const hooks = {};
  for (const h of HOOKS) {
    const m = new RegExp(`^ {4}"?${h.replaceAll(".", "\\.")}"?\\?: \\(input: \\{([^}]*)\\}`, "m").exec(types);
    hooks[h] = m ? sorted(Object.fromEntries([...m[1].matchAll(/(\w+\??): ([^;]+);/g)].map((x) => [x[1], x[2]]))) : "gone";
  }
  return {
    files: {
      "contract/server.json": server(doc),
      "contract/plugin.json": { events: events(doc), hooks },
      "contract/db.json": { file: path.relative(path.join(dir, "home"), file).replaceAll("\\", "/"), tables },
    },
    notes: [`opencode-ai ${(await opencode("--version")).trim()}`],
  };
}
