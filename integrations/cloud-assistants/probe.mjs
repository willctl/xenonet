// Reads what XenoNet uses of OpenAI's tunnel-client from its source at the
// version's tag: the flags XenoNet runs it with, the keys of the profile it
// writes, the health fields it reads and the ids it takes.
import { read } from "../../scripts/model-prices.mjs";

const REPO = "https://github.com/openai/tunnel-client";
const FLAGS = ["explain", "health.url-file", "profile-file"];

const tags = (text, kind) => [...text.matchAll(new RegExp(`\\b${kind}:"([a-z0-9_]+)`, "g"))].map((m) => m[1]);
const sorted = (list) => [...new Set(list)].sort();

export async function probe({ versions, run }) {
  const version = versions["openai/tunnel-client"].replace(/^v/, "");
  // Its tags have a name after the version: v0.0.9--context-conduit-topaz.
  const ls = await run("git", ["ls-remote", "--tags", REPO]);
  if (ls.code !== 0) throw new Error(`couldn't list tunnel-client's tags: ${ls.stderr.slice(0, 300)}`);
  const at = ls.stdout.split("\n").map((l) => l.split("\t")[1] ?? "").find((r) => r === `refs/tags/v${version}` || (r.startsWith(`refs/tags/v${version}--`) && !r.endsWith("^{}")));
  if (!at) throw new Error(`tunnel-client has no tag for ${version}`);
  const file = (f) => read(run, `https://raw.githubusercontent.com/openai/tunnel-client/${at.slice("refs/tags/".length)}/${f}`);
  const [config, fileConfig, doctor, health, mcp, operations] = await Promise.all(
    ["pkg/runtimeconfig/config.go", "pkg/runtimeconfig/file_config.go", "cmd/client/doctor_command.go", "pkg/healthstate/health.go", "pkg/healthstate/mcp.go", "pkg/healthstate/operations.go"].map(file),
  );
  const id = /tunnelIDPattern\s*=\s*regexp\.MustCompile\(`([^`]+)`\)/.exec(config);
  if (!id) throw new Error("tunnel-client no longer has a tunnelIDPattern");
  const out = {
    flags: FLAGS.filter((f) => config.includes(`"${f}"`) || doctor.includes(`"${f}"`)),
    health_fields: sorted([health, mcp, operations].flatMap((t) => tags(t, "json"))),
    health_status: sorted([...health.matchAll(/^\s*Status\w+\s+Status = "(\w+)"/gm)].map((m) => m[1])),
    profile_keys: sorted(tags(fileConfig, "yaml")),
    tunnel_id: id[1],
  };
  return { files: { "contract/tunnel-client.json": out }, notes: [] };
}
