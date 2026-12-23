// What XenoNet relies on of OpenAI's sign-in and plan limits, taken from a
// real Codex: it signs in, refreshes, is refused and signs out against a
// made-up OpenAI on 127.0.0.1 (session.mjs). The plans' names come from
// Codex's source at the same version, since no command prints them.
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const SOURCE = (version, file) => `https://raw.githubusercontent.com/openai/codex/rust-v${version}/codex-rs/${file}`;

// The body of `fn name` in Rust source, and its match arms as [variants, value].
const arms = (rust, name) => {
  const body = rust.slice(rust.indexOf(`fn ${name}(`));
  return [...body.slice(0, body.indexOf("\n    }\n")).matchAll(/((?:Self::\w+\s*\|?\s*)+)=>\s*"([^"]+)"/g)].flatMap(([, variants, value]) => [...variants.matchAll(/Self::(\w+)/g)].map(([, v]) => [v, value]));
};

export async function probe({ dir, versions, run }) {
  const version = versions["@openai/codex"];
  const ok = async (what, ...args) => {
    const out = await run(...args);
    if (out.code !== 0) throw new Error(`${what}: ${(out.stderr || out.stdout).trim().slice(-600)}`);
    return out.stdout;
  };
  await ok("installing Codex", "npm", ["install", "--prefix", dir, "--no-audit", "--no-fund", `@openai/codex@${version}`], { cwd: dir, timeout: 100e3 });
  const codex = path.join(dir, "node_modules", "@openai", "codex", "bin", "codex.js");

  // Codex's own addresses: a sign-in here goes to a stand-in, so that these
  // are the ones it goes to otherwise is read from the program.
  const vendor = path.join(dir, "node_modules", "@openai");
  const program = fs.readdirSync(vendor, { recursive: true }).find((f) => /vendor[\\/][^\\/]+[\\/]bin[\\/]codex(\.exe)?$/.test(f));
  const bytes = fs.readFileSync(path.join(vendor, program));
  const addresses = ["https://auth.openai.com/oauth/revoke", "https://auth.openai.com/oauth/token"].filter((a) => bytes.includes(a));

  const home = path.join(dir, "home");
  const work = path.join(dir, "scenes");
  fs.mkdirSync(home, { recursive: true });
  fs.mkdirSync(work, { recursive: true });
  fs.chmodSync(codex, 0o755);
  const driver = fileURLToPath(new URL("./session.mjs", import.meta.url));
  const seen = JSON.parse(await ok("signing in", process.execPath, [driver, codex, work], { cwd: work, home, timeout: 110e3, clean: true }));

  const plans = await ok("reading Codex's plans", "curl", ["-fsSL", "--max-time", "30", SOURCE(version, "protocol/src/auth.rs")], {});
  const label = new Map(arms(plans, "display_name"));
  const names = Object.fromEntries(arms(plans, "raw_value").map(([variant, raw]) => [raw, label.get(variant)]).sort(([a], [b]) => (a < b ? -1 : 1)));

  const { limits, ...signIn } = seen;
  return { files: { "contract/sign-in.json": { addresses, ...signIn }, "contract/limits.json": limits, "contract/plans.json": names }, notes: [] };
}
