// Downloads OpenShell's command from its release and asks it for the options
// XenoNet's steps use (contract/cli.json), and reads the facts no help text
// says from the source at the same tag (contract/gateway.json): a new
// sandbox's longest name, its phases, and the fields of a listing.
import fs from "node:fs";
import path from "node:path";

const REPO = "ai-openshell/openshell";

// What Adytum's OpenShell driver passes (openshell.rs builds every step
// through it).
const USED = {
  "sandbox create": ["--name", "--from", "--label", "--detach", "--provider", "--policy"],
  "sandbox list": ["--selector", "--output"],
  "sandbox get": ["--output"],
  "sandbox exec": ["--no-login-shell", "--timeout"],
  "sandbox upload": ["--no-git-ignore"],
  "sandbox delete": [],
  "policy get": ["--full"],
  logs: ["--since", "--source"],
};
const FIELDS = ["name", "phase", "exit_code"];

const asset = () => {
  const cpu = process.arch === "arm64" ? "aarch64" : "x86_64";
  if (process.platform === "linux") return `openshell-${cpu}-unknown-linux-musl.tar.gz`;
  if (process.platform === "darwin" && cpu === "aarch64") return "openshell-aarch64-apple-darwin.tar.gz";
  throw new Error("OpenShell has no command for this computer");
};

export async function probe({ dir, versions, run }) {
  const tag = versions[REPO];
  if (!tag) throw new Error("the probe needs the version to read");
  const must = async (cmd, args, options) => {
    const r = await run(cmd, args, options);
    if (r.code !== 0) throw new Error(`${cmd} ${args[0]} failed: ${(r.stderr || r.stdout).slice(-400)}`);
    return r.stdout;
  };
  const fetched = (url, to) => must("curl", ["--fail", "--silent", "--show-error", "--location", "--proto", "=https", "--output", to, url]);
  const source = async (file) => {
    const to = path.join(dir, path.basename(file));
    await fetched(`https://raw.githubusercontent.com/${REPO}/${tag}/${file}`, to);
    return fs.readFileSync(to, "utf8");
  };
  await fetched(`https://github.com/${REPO}/releases/download/${tag}/${asset()}`, path.join(dir, "openshell.tar.gz"));
  await must("tar", ["-xzf", path.join(dir, "openshell.tar.gz"), "-C", dir]);
  const openshell = path.join(dir, "openshell");
  const commands = {};
  for (const [command, options] of Object.entries(USED)) {
    const help = await must(openshell, [...command.split(" "), "--help"], { clean: true });
    // "-o, --output <OUTPUT>": the whole of how an option is written.
    const written = (name) => help.split("\n").map((l) => l.trim()).find((l) => new RegExp(`^(-\\w, )?${name}(?![\\w-])`).test(l)) ?? null;
    commands[command] = { usage: /^\s+openshell .*$/m.exec(help.slice(help.indexOf("USAGE")))?.[0].trim() ?? null, options: Object.fromEntries(options.map((o) => [o, written(o)])) };
  }
  const create = await must(openshell, ["sandbox", "create", "--help"], { clean: true });
  const limits = await source("crates/openshell-server/src/grpc/mod.rs");
  const phases = await source("crates/openshell-cli/src/commands/common.rs");
  const listing = await source("crates/openshell-cli/src/run.rs");
  const output = await source("crates/openshell-cli/src/output.rs");
  const names = /fn phase_name[\s\S]*?\n\}/.exec(phases)?.[0] ?? "";
  const fields = /fn sandbox_to_json[\s\S]*?\n\}/.exec(listing)?.[0].split("\n    serde_json::json!({").at(-1) ?? "";
  return {
    files: {
      "contract/cli.json": commands,
      "contract/gateway.json": {
        // How long create waits without progress before it gives up.
        createSeconds: Number(/--timeout <SECONDS>\n[^\n]*default: (\d+)/.exec(create)?.[1]),
        longestName: Number(/const MAX_ROUTABLE_NAME_LEN: usize = (\d+);/.exec(limits)?.[1]),
        phases: [...new Set([...names.matchAll(/=> "(\w+)"/g)].map((m) => m[1]))].sort(),
        sandboxFields: FIELDS.filter((f) => new RegExp(`^        "${f}": `, "m").test(fields)),
        page: ["next_page_token"].filter((k) => output.includes(`"${k}".to_string()`)),
      },
    },
    notes: [],
  };
}
