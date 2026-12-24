// The Rust release XenoNet builds with, as its channel manifest describes it:
// the parts rustup installs from it for the platforms XenoNet ships for. A
// component or a target that leaves a release shows here before a build fails.
const COMPONENTS = ["cargo", "clippy-preview", "llvm-tools-preview", "rust-std", "rustc", "rustfmt-preview"];
const HOSTS = ["aarch64-apple-darwin", "aarch64-unknown-linux-gnu", "x86_64-apple-darwin", "x86_64-pc-windows-msvc", "x86_64-unknown-linux-gnu"];
const TARGETS = [...HOSTS, "aarch64-pc-windows-msvc"].sort();

export async function probe({ versions, run }) {
  const version = versions["rust-lang/rust"];
  const got = await run("curl", ["-sSfL", "--max-time", "60", `https://static.rust-lang.org/dist/channel-rust-${version}.toml`]);
  if (got.code !== 0) throw new Error(`Rust ${version}'s manifest couldn't be read: ${got.stderr.trim()}`);
  const available = new Set();
  // [pkg.<name>.target.<triple>] followed by available = true.
  for (const [, name, target] of got.stdout.matchAll(/^\[pkg\.([\w-]+)\.target\.([\w.-]+)\]\navailable = true$/gm)) available.add(`${name} ${target}`);
  if (!available.size) throw new Error(`Rust ${version}'s manifest isn't in the form this probe reads`);
  const components = {};
  for (const name of COMPONENTS) components[name] = (name === "rust-std" ? TARGETS : HOSTS).filter((t) => available.has(`${name} ${t}`));
  const release = /^\[pkg\.rust\]\nversion = "(\S+)/m.exec(got.stdout)?.[1] ?? null;
  return { files: { "contract/release.json": { release, components } }, notes: [] };
}
