// Reads the paths and fields XenoNet uses from OpenRouter's own client,
// @openrouter/sdk, which is generated from its OpenAPI document. Nothing is
// asked of OpenRouter, so it needs no key.
import fs from "node:fs";
import path from "node:path";

// The fields of a schema in the generated source, at its own indent.
function fields(text, schema) {
  const at = text.indexOf(`export const ${schema} = z.object({\n`);
  if (at < 0) throw new Error(`@openrouter/sdk has no ${schema}`);
  const body = text.slice(at, text.indexOf("\n})", at));
  return [...body.matchAll(/^ {4}(\w+):/gm)].map((m) => m[1]).sort();
}

export async function probe({ dir, versions, run }) {
  const r = await run("npm", ["install", "--prefix", dir, "--ignore-scripts", "--no-audit", "--no-fund", `@openrouter/sdk@${versions["@openrouter/sdk"]}`]);
  if (r.code !== 0) throw new Error(`npm couldn't install @openrouter/sdk: ${r.stderr.slice(0, 300)}`);
  const read = (file) => fs.readFileSync(path.join(dir, "node_modules/@openrouter/sdk/esm", file), "utf8");
  const route = (file) => {
    const m = /pathToFunc\("([^"]+)"\)/.exec(read(file));
    if (!m) throw new Error(`${file} asks no path`);
    return m[1];
  };
  const base = /"(https:\/\/openrouter\.ai\/api\/v1)"/.exec(read("lib/config.js"))?.[1];
  if (!base) throw new Error("@openrouter/sdk no longer goes to openrouter.ai/api/v1");
  const response = read("models/decisionsv1response.js");
  const api = {
    base,
    decisions: {
      path: route("funcs/decisionsCreate.js"),
      request: fields(read("models/decisionsv1request.js"), "DecisionsV1Request$outboundSchema"),
      provider: fields(read("models/providerpreferences.js"), "ProviderPreferences$outboundSchema"),
      response: fields(response, "DecisionsV1Response$inboundSchema"),
      usage: fields(response, "DecisionsV1ResponseUsage$inboundSchema"),
    },
    key: { path: route("funcs/apiKeysGetCurrentKeyMetadata.js"), response: fields(read("models/operations/getcurrentkey.js"), "GetCurrentKeyData$inboundSchema") },
  };
  return { files: { "contract/api.json": api }, notes: [] };
}
