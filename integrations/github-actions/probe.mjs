// The commit each action's release tag names, which the workflows pin, and
// the inputs it takes. Reads the repositories with git: no sign-in.
import path from "node:path";

export async function probe({ dir, versions, run }) {
  const actions = {};
  for (const [name, version] of Object.entries(versions)) {
    const at = path.join(dir, name.replace("/", "-"));
    const git = async (...args) => {
      const r = await run("git", args);
      if (r.code !== 0) throw new Error(`git ${args[0]} of ${name}: ${r.stderr.trim().split("\n").at(-1)}`);
      return r.stdout.trim();
    };
    await git("clone", "--quiet", "--depth", "1", "--branch", `v${version}`, "--", `https://github.com/${name}`, at);
    const yml = await git("-C", at, "show", "HEAD:action.yml");
    const inputs = yml.split(/^inputs:\s*$/m)[1]?.split(/^\S/m)[0] ?? "";
    actions[name] = { version, commit: await git("-C", at, "rev-parse", "HEAD"), inputs: [...inputs.matchAll(/^ {2}([\w-]+):/gm)].map((m) => m[1]).sort() };
  }
  return { files: { "contract/actions.json": actions }, notes: [] };
}
