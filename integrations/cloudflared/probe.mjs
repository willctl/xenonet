// What XenoNet uses of cloudflared, read from the source of a release, as
// the Go module proxy serves it: its flags, the words of the lines XenoNet
// reads, and that a settings file's rules win over --url.
import { mkdir, readFile, readdir } from "node:fs/promises";

const MODULE = "github.com/cloudflare/cloudflared";

export async function probe({ dir, versions, run }) {
  const tag = versions.cloudflared;
  const curl = async (url, file) => {
    const got = await run("curl", ["-fsSL", "-m", "90", "-o", file, url], {});
    if (got.code !== 0) throw new Error(`couldn't fetch ${url}: ${got.stderr}`);
  };
  // A release is a plain tag, which the proxy names by its commit.
  await curl(`https://proxy.golang.org/${MODULE}/@v/${tag}.info`, `${dir}/info.json`);
  const { Version } = JSON.parse(await readFile(`${dir}/info.json`, "utf8"));
  await curl(`https://proxy.golang.org/${MODULE}/@v/${Version}.zip`, `${dir}/src.zip`);
  await mkdir(`${dir}/src`);
  const un = await run("unzip", ["-q", `${dir}/src.zip`, "-d", `${dir}/src`], {});
  if (un.code !== 0) throw new Error(`couldn't unpack cloudflared's source: ${un.stderr}`);
  const root = `${dir}/src/github.com/cloudflare/${(await readdir(`${dir}/src/github.com/cloudflare`))[0]}`;
  const [cmd, flags, quick, observer, ingress] = await Promise.all(
    ["cmd/cloudflared/tunnel/cmd.go", "cmd/cloudflared/flags/flags.go", "cmd/cloudflared/tunnel/quick_tunnel.go", "connection/observer.go", "ingress/ingress.go"].map((f) => readFile(`${root}/${f}`, "utf8")),
  );
  const fromConfigAndCli = /func ParseIngressFromConfigAndCLI[\s\S]*?\n}\n/.exec(ingress)?.[0] ?? "";
  const at = (s) => fromConfigAndCli.indexOf(s);
  return {
    files: {
      "contract/cloudflared.json": {
        flags: {
          config: /Name: +"config"/.test(cmd),
          "no-autoupdate": /NoAutoUpdate = "no-autoupdate"/.test(flags) && /cfdflags\.NoAutoUpdate/.test(cmd),
          url: /Name: +"url"/.test(cmd),
        },
        lines: {
          registered: /Msg\("(Registered tunnel connection)"\)/.exec(observer)?.[1] ?? "gone",
          offline: /errors\.Wrap\(err, "(failed to request quick Tunnel)"\)/.exec(quick)?.[1] ?? "gone",
        },
        quickService: /Name: +"quick-service",[\s\S]*?Value: +"([^"]+)"/.exec(cmd)?.[1] ?? "gone",
        settingsRulesWinOverUrl: at("ParseIngress(conf)") >= 0 && at("ParseIngress(conf)") < at("parseCLIIngress("),
      },
    },
    notes: [],
  };
}
