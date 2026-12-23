// Hermes Agent's source at a release, read for the part XenoNet depends on:
// the plugin hooks and what they're passed, the session database's columns,
// the state files' fields and the tools' names. Nothing of Hermes's is run.
// Its PyPI package stopped at 0.19.0, so this reads the repository, and only
// the folders below, since all of it is half a gigabyte.
import path from "node:path";
import { fileURLToPath } from "node:url";

const HERE = path.dirname(fileURLToPath(import.meta.url));
const REPO = "NousResearch/hermes-agent";
const FOLDERS = ["/agent/", "/cron/", "/gateway/status.py", "/hermes_cli/hooks.py", "/hermes_cli/plugin*.py", "/hermes_cli/process_identity.py",
  "/persistence/sqlite/_schema_ddl.py", "/scripts/write_install_stamp.py", "/terminal_backends/*.py", "/tools/"];

export async function probe({ dir, versions, run }) {
  const version = versions[REPO];
  const src = path.join(dir, "src");
  const git = async (args) => {
    const got = await run("git", args, { cwd: dir, timeout: 90_000 });
    if (got.code !== 0) throw new Error(`git ${args[0]} failed: ${got.stderr.slice(-400)}`);
  };
  await git(["-c", "advice.detachedHead=false", "clone", "-q", "--depth", "1", "--filter=blob:none", "--no-checkout", "-b", `v${version.replace(/^v/, "")}`, `https://github.com/${REPO}`, src]);
  await git(["-C", src, "sparse-checkout", "set", "--no-cone", ...FOLDERS]);
  await git(["-C", src, "-c", "advice.detachedHead=false", "checkout", "-q"]);
  const read = await run("python3", ["-I", path.join(HERE, "read.py"), src], { cwd: dir, timeout: 60_000 });
  if (read.code !== 0) throw new Error(`Hermes ${version} isn't laid out as read.py knows it: ${read.stderr.slice(-600)}`);
  return { files: JSON.parse(read.stdout), notes: [] };
}
