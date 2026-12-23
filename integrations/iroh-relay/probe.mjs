// The settings an iroh-relay takes from its config file, its health route
// and the relays n0 runs, read from the published crates.
import { mkdir, readFile } from "node:fs/promises";

export async function probe({ dir, versions, run }) {
  const crate = async (name, version, file) => {
    const got = await run("curl", ["-fsSL", "-m", "60", "-o", `${dir}/${name}.crate`, `https://static.crates.io/crates/${name}/${name}-${version}.crate`], {});
    if (got.code !== 0) throw new Error(`couldn't fetch ${name} ${version}: ${got.stderr}`);
    await mkdir(`${dir}/src`, { recursive: true });
    const un = await run("tar", ["-xzf", `${dir}/${name}.crate`, "-C", `${dir}/src`], {});
    if (un.code !== 0) throw new Error(`couldn't unpack ${name}: ${un.stderr}`);
    return readFile(`${dir}/src/${name}-${version}/${file}`, "utf8");
  };
  const v = versions["iroh-relay"];
  const main = await crate("iroh-relay", v, "src/main.rs");
  const server = await readFile(`${dir}/src/iroh-relay-${v}/src/server.rs`, "utf8");
  const defaults = await crate("iroh", versions.iroh ?? v, "src/defaults.rs");
  const block = (kind, name) => new RegExp(`\\n${kind} ${name} {([\\s\\S]*?)\\n}`).exec(main)?.[1] ?? "";
  const keys = (name) => [...block("struct", name).matchAll(/^ {4}(\w+): /gm)].map((m) => m[1]).sort();
  const prod = /pub mod prod {([\s\S]*?)\n}/.exec(defaults)?.[1] ?? "";
  return {
    files: {
      "contract/relay.json": {
        config: keys("Config"),
        tls: keys("TlsConfig"),
        certModes: [...block("enum", "CertMode").matchAll(/^ {4}(\w+),/gm)].map((m) => m[1]).sort(),
        healthz: /Method::GET, "\/healthz"/.test(server) && /struct \w+ {\s*status: &'static str,\s*version: &'static str,/.test(server),
        n0Relays: [...prod.matchAll(/_RELAY_HOSTNAME: &str = "([^"]+)"/g)].map((m) => m[1]).sort(),
      },
    },
    notes: [],
  };
}
