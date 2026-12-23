// The part of Spotify's Web API that XenoNet's remote uses, read from the
// OpenAPI document Spotify publishes for its Personal tier. Spotify's own
// copy is behind its developer site; this reads the mirror of it that
// sonallux/spotify-web-api keeps on GitHub, unchanged.
import yaml from "js-yaml";

const DOC = "https://raw.githubusercontent.com/sonallux/spotify-web-api/main/official-spotify-open-api.yml";
const CALLS = [
  ["get", "/me/player"],
  ["put", "/me/player/play"],
  ["put", "/me/player/pause"],
  ["post", "/me/player/next"],
  ["post", "/me/player/previous"],
  ["put", "/me/player/volume"],
];

export async function probe({ dir, run }) {
  const file = `${dir}/openapi.yml`;
  const got = await run("curl", ["-fsSL", "-m", "60", "-o", file, DOC], {});
  if (got.code !== 0) throw new Error(`couldn't fetch Spotify's OpenAPI document: ${got.stderr}`);
  const { readFile } = await import("node:fs/promises");
  const doc = yaml.load(await readFile(file, "utf8"));
  const at = (ref) => ref.slice(2).split("/").reduce((o, k) => o[k], doc);
  const open = (o) => (o?.$ref ? at(o.$ref) : o);
  const calls = CALLS.map(([method, path]) => {
    const op = doc.paths[path]?.[method];
    if (!op) return { method, path, gone: true };
    return {
      method,
      path,
      deprecated: !!op.deprecated,
      query: (op.parameters ?? []).map((p) => open(p)).filter((p) => p.in === "query").map((p) => p.name).sort(),
      scopes: (op.security ?? []).flatMap((s) => Object.values(s).flat()).sort(),
      statuses: Object.keys(op.responses).sort(),
    };
  });
  // A schema's fields with their types, through its allOf parts.
  const fields = (schema) => {
    const s = open(schema);
    const own = Object.fromEntries(Object.entries(s.properties ?? {}).map(([k, v]) => [k, { type: open(v).type ?? "object", nullable: !!v.nullable }]));
    return Object.assign({}, ...(s.allOf ?? []).map(fields), own);
  };
  const pick = (o, keys) => Object.fromEntries(keys.map((k) => [k, o[k] ?? "gone"]));
  const s = doc.components.schemas;
  const player = fields(s.CurrentlyPlayingContextObject);
  const oauth = doc.components.securitySchemes.oauth_2_0.flows.authorizationCode;
  return {
    files: {
      "contract/web-api.json": {
        server: doc.servers[0].url,
        authorize: oauth.authorizationUrl,
        token: oauth.tokenUrl,
        calls,
        additional_types: /Valid types are: `track` and `episode`/.test(JSON.stringify(doc.components.parameters.QueryAdditionalTypes)) ? ["track", "episode"] : "changed",
        player: pick(player, ["currently_playing_type", "device", "is_playing", "item"]),
        device: pick(fields(s.DeviceObject), ["id", "name", "supports_volume", "volume_percent"]),
        episode: pick(fields(s.EpisodeObject), ["external_urls", "name", "show"]),
        track: pick(fields(s.TrackObject), ["artists", "external_urls", "name"]),
        error: pick(fields(s.ErrorObject), ["message", "status"]),
      },
    },
    notes: [],
  };
}
