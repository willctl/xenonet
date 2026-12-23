// What XenoNet uses of Tailscale, read from the source of a release, as
// the Go module proxy serves it: the flags of `tailscale funnel`, the
// states and fields of its JSON, and the capabilities Funnel needs.
import { mkdir, readFile } from "node:fs/promises";

export async function probe({ dir, versions, run }) {
  const v = `v${versions["tailscale.com"].replace(/^v/, "")}`;
  const got = await run("curl", ["-fsSL", "-m", "90", "-o", `${dir}/src.zip`, `https://proxy.golang.org/tailscale.com/@v/${v}.zip`], {});
  if (got.code !== 0) throw new Error(`couldn't fetch Tailscale's source: ${got.stderr}`);
  const files = ["cmd/tailscale/cli/serve_v2.go", "cmd/tailscale/cli/serve_legacy.go", "ipn/backend.go", "ipn/serve.go", "ipn/ipnstate/ipnstate.go", "tailcfg/nodecap/nodecap.go"];
  await mkdir(`${dir}/src`);
  const un = await run("unzip", ["-q", `${dir}/src.zip`, ...files.map((f) => `tailscale.com@${v}/${f}`), "-d", `${dir}/src`], {});
  if (un.code !== 0) throw new Error(`couldn't unpack Tailscale's source: ${un.stderr}`);
  const [cli, legacy, backend, serve, state, caps] = await Promise.all(files.map((f) => readFile(`${dir}/src/tailscale.com@${v}/${f}`, "utf8")));
  // The names a struct's fields have in JSON.
  const fields = (text, name) => {
    const body = new RegExp(`type ${name} struct {([\\s\\S]*?)\\n}`).exec(text)?.[1] ?? "";
    return [...body.matchAll(/^\t([A-Z]\w*)(?:, [A-Z]\w*)* +[^\n`]*(?:`json:"([^",]*)[^`]*`)?/gm)].map((m) => m[2] || m[1]).filter((n) => n !== "-");
  };
  const has = (all, used) => Object.fromEntries(used.map((f) => [f, all.includes(f)]));
  return {
    files: {
      "contract/tailscale.json": {
        funnelFlags: Object.fromEntries(["bg", "https", "set-path", "yes"].map((f) => [f, new RegExp(`fs\\.\\w+\\(&e\\.\\w+, "${f}"`).test(cli)])),
        funnelStatusJson: /fs\.BoolVar\(&e\.json, "json"/.test(cli),
        states: [.../var stateStrings = \[\.\.\.\]string{([\s\S]*?)}/.exec(backend)[1].matchAll(/"(\w+)"/g)].map((m) => m[1]).sort(),
        status: has(fields(state, "Status"), ["BackendState", "Self", "Version"]),
        self: has(fields(state, "PeerStatus"), ["CapMap", "DNSName"]),
        serveConfig: has(fields(serve, "ServeConfig"), ["AllowFunnel", "Web"]),
        handler: has(fields(serve, "HTTPHandler"), ["Proxy"]),
        capabilities: Object.fromEntries(["Funnel", "FunnelPorts", "HTTPS"].map((c) => [c, new RegExp(`\\b${c} +Cap = "([^"]+)"`).exec(caps)?.[1] ?? "gone"])),
        waitsForThePerson: /Block until feature is enabled/.test(legacy),
      },
    },
    notes: [],
  };
}
