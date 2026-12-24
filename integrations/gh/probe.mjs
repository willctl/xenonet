// Downloads gh's release and signs two made-up accounts in, against a stand-in
// for GitHub on 127.0.0.1, so gh itself writes the hosts.yml that XenoNet
// reads. gh talks plain HTTP to github.localhost, its own name for a
// development server, which the stand-in answers as an HTTP proxy.
import { spawn } from "node:child_process";
import fs from "node:fs";
import http from "node:http";
import path from "node:path";
import { fileURLToPath } from "node:url";

const HERE = fileURLToPath(import.meta.url);
// The flags scripts/release-draft.mjs and .github/workflows/ci.yml pass.
const FLAGS = {
  "release create": ["--draft", "--notes-file", "--title", "--verify-tag"],
  "release download": ["--output", "--pattern", "--repo"],
  "release upload": ["--clobber"],
  "release view": ["--json"],
};

export async function probe({ dir, versions, run }) {
  const version = versions["cli/cli"].replace(/^v/, "");
  const os = { linux: "linux", darwin: "macOS" }[process.platform];
  const arch = { x64: "amd64", arm64: "arm64" }[process.arch];
  if (!os || !arch) throw new Error(`this probe has no gh for ${process.platform} ${process.arch}`);
  const name = `gh_${version}_${os}_${arch}`;
  const archive = path.join(dir, os === "linux" ? "gh.tar.gz" : "gh.zip");
  const got = await run("curl", ["-fsSL", "-o", archive, `https://github.com/cli/cli/releases/download/v${version}/${name}.${os === "linux" ? "tar.gz" : "zip"}`], { timeout: 60_000 });
  if (got.code !== 0) throw new Error(`gh ${version} couldn't be downloaded: ${got.stderr.slice(-300)}`);
  // bsdtar, which macOS has as tar, reads a zip too.
  const out = await run("tar", ["-xf", archive, "-C", dir], { timeout: 30_000 });
  if (out.code !== 0) throw new Error(`gh's archive didn't open: ${out.stderr.slice(-300)}`);
  const gh = path.join(dir, name, "bin", "gh");
  const played = await run(process.execPath, [HERE, "--sign-in", gh, dir], { clean: true, home: path.join(dir, "home"), cwd: dir, timeout: 60_000 });
  if (played.code !== 0) throw new Error(`gh didn't sign in: ${played.stderr.slice(-600)}`);
  return JSON.parse(fs.readFileSync(path.join(dir, "answer.json"), "utf8"));
}

// ---- inside the clean command

function gh(program, args, env, input = "") {
  return new Promise((ok, no) => {
    const child = spawn(program, args, { env: { ...process.env, GH_NO_UPDATE_NOTIFIER: "1", ...env } });
    let said = "";
    for (const s of [child.stdout, child.stderr]) s.on("data", (d) => (said += d));
    child.on("error", no);
    child.on("close", (code) => (code === 0 ? ok(said) : no(new Error(`gh ${args.slice(0, 2).join(" ")} ended with ${code}: ${said.slice(-400)}`))));
    child.stdin.end(input);
  });
}

async function signIn(program, dir) {
  // Whose token it is, by the token.
  const server = http.createServer((req, res) => {
    const login = /made-up-(\S+)/.exec(req.headers.authorization ?? "")?.[1];
    req.resume();
    req.on("end", () => {
      res.setHeader("content-type", "application/json");
      res.setHeader("x-oauth-scopes", "gist, read:org, repo, workflow");
      res.end(JSON.stringify(req.url.includes("graphql") ? { data: { viewer: { login } } } : { login }));
    });
  });
  await new Promise((ok) => server.listen(0, "127.0.0.1", ok));
  const files = {};
  const config = path.join(process.env.HOME, ".config", "gh");
  const env = { HTTP_PROXY: `http://127.0.0.1:${server.address().port}`, http_proxy: `http://127.0.0.1:${server.address().port}` };
  for (const login of ["nova-dev", "orbitworks"]) {
    await gh(program, ["auth", "login", "--hostname", "github.localhost", "--git-protocol", "https", "--insecure-storage", "--with-token"], env, `made-up-${login}\n`);
  }
  const read = (at) => fs.readFileSync(path.join(at, "hosts.yml"), "utf8");
  files["contract/hosts.yml"] = read(config);
  // The folders gh keeps it in, as the environment names them.
  const moved = {};
  for (const [key, value, at] of [
    ["GH_CONFIG_DIR", path.join(dir, "a"), path.join(dir, "a")],
    ["XDG_CONFIG_HOME", path.join(dir, "b"), path.join(dir, "b", "gh")],
    ["GH_CONFIG_DIR=''", "", config],
  ]) {
    await gh(program, ["auth", "login", "--hostname", "github.localhost", "--git-protocol", "https", "--insecure-storage", "--with-token"], { ...env, [key.split("=")[0]]: value }, "made-up-nova-dev\n");
    moved[key] = read(at).includes("user: nova-dev") ? (at === config ? "~/.config/gh" : at.replace(value, "$" + key)) : "elsewhere";
  }
  const flags = {};
  for (const [command, want] of Object.entries(FLAGS)) {
    const help = await gh(program, [...command.split(" "), "--help"], {});
    flags[command] = want.filter((f) => new RegExp(`${f}\\b`).test(help));
  }
  const fields = await gh(program, ["release", "view", "--help"], {});
  flags["release view --json"] = ["isDraft"].filter((f) => fields.includes(f));
  files["contract/cli.json"] = { config: moved, flags };
  server.close();
  fs.writeFileSync(path.join(dir, "answer.json"), JSON.stringify({ files, notes: [] }));
}

if (process.argv[1] && path.resolve(process.argv[1]) === HERE && process.argv[2] === "--sign-in") await signIn(process.argv[3], process.argv[4]);
