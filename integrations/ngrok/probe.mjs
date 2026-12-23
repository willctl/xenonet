// The flags of `ngrok http`, from the data ngrok's own docs are generated
// from. The agent is closed source and its download host isn't a package
// registry, so its log lines aren't checked here.
import { readFile } from "node:fs/promises";

const DOCS = "https://raw.githubusercontent.com/ngrok/ngrok-docs/main";
// The log flags belong to every command, but the docs list them under
// `ngrok api` alone.
const USED = { "ngrok http": ["inspect", "url"], "ngrok api": ["log", "log-format"] };

export async function probe({ dir, run }) {
  const get = async (path, name) => {
    const got = await run("curl", ["-fsSL", "-m", "60", "-o", `${dir}/${name}`, `${DOCS}/${path}`], {});
    if (got.code !== 0) throw new Error(`couldn't fetch ngrok's ${path}: ${got.stderr}`);
    return readFile(`${dir}/${name}`, "utf8");
  };
  const commands = new Map();
  const walk = (o) => {
    if (!o || typeof o !== "object") return;
    if (o.full_name && Array.isArray(o.flags) && o.usage) commands.set(o.full_name, o);
    for (const v of Object.values(o)) walk(v);
  };
  walk(JSON.parse(await get("data/generated/cli.json", "cli.json")));
  const flags = {};
  for (const [name, used] of Object.entries(USED)) {
    const of = [...commands.values()].filter((c) => c.full_name === name || c.full_name.startsWith(`${name} `)).flatMap((c) => c.flags);
    for (const flag of used) {
      const f = of.find((x) => x.full_name === flag);
      flags[flag] = f ? { under: name, description: f.description, deprecated: !!f.deprecated } : "gone";
    }
  }
  const latest = /### ngrok Agent (\d+\.\d+\.\d+)/.exec(await get("gateway/agent/changelog.mdx", "changelog.mdx"))?.[1] ?? null;
  return { files: { "contract/flags.json": { flags } }, notes: latest ? [`the changelog's newest agent is ${latest}`] : [] };
}
