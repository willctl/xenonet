// Downloads OpenShell's command from its release and asks it for the options
// XenoNet's steps use (contract/cli.json); has it make, list and show a
// sandbox of a made-up gateway that speaks the protocol of the same tag, and
// records what it asked for and printed (contract/sandbox.json); and reads a
// gateway's own limits, which only its source says (contract/gateway.json).
import fs from "node:fs";
import { createRequire } from "node:module";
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
// The fields of a sandbox and of a page XenoNet reads.
const FIELDS = ["name", "phase", "exit_code"];
const NAME = "xeno-0123456789abcd";
const LABEL = `xenonet-job=${NAME}`;

// A gateway with one sandbox: the one it's asked to make, whose program then
// ends. `asked` holds each request.
async function gateway(dir, protos) {
  const load = createRequire(path.join(dir, "package.json"));
  const grpc = load("@grpc/grpc-js");
  const types = load("@grpc/proto-loader").loadSync("openshell.proto", { includeDirs: [protos], keepCase: true, defaults: true });
  const { service } = grpc.loadPackageDefinition(types).openshell.v1.OpenShell;
  const asked = {};
  let sandbox = null;
  const answers = {
    CreateSandbox: ({ name, labels }) => ({ sandbox: (sandbox = { metadata: { name, labels, id: "made-up", workspace: "default" }, status: { phase: "SANDBOX_PHASE_READY" } }) }),
    GetSandbox: () => ({ sandbox: { ...sandbox, status: { phase: "SANDBOX_PHASE_COMPLETED", exit_code: 0 } } }),
    ListSandboxes: ({ label_selector }) => ({ sandboxes: sandbox && label_selector === LABEL ? [sandbox] : [] }),
  };
  const server = new grpc.Server();
  server.addService(service, Object.fromEntries(Object.keys(service).map((method) => [method, (call, answer) => {
    asked[method] = call.request;
    if (typeof answer === "function") answer(null, answers[method]?.(call.request) ?? {});
    else call.end();
  }])));
  const port = await new Promise((resolve, reject) => server.bindAsync("127.0.0.1:0", grpc.ServerCredentials.createInsecure(), (e, p) => (e ? reject(e) : resolve(p))));
  return { asked, server, url: `http://127.0.0.1:${port}` };
}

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
  const source = async (file, into = dir) => {
    const to = path.join(into, path.basename(file));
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
  const protos = path.join(dir, "proto");
  fs.mkdirSync(protos);
  const wanted = ["openshell.proto"];
  for (const file of wanted) {
    const text = await source(`proto/${file}`, protos);
    for (const [, name] of text.matchAll(/^import "([\w.]+\.proto)";/gm)) if (!wanted.includes(name)) wanted.push(name);
  }
  fs.writeFileSync(path.join(dir, "package.json"), '{ "private": true }\n');
  await must(process.platform === "win32" ? "npm.cmd" : "npm", ["install", "--prefix", dir, "--no-audit", "--no-fund", "--ignore-scripts", "@grpc/grpc-js@1", "@grpc/proto-loader@0.8"]);
  const made = await gateway(dir, protos);
  let sandbox;
  try {
    const ask = async (...args) => must(openshell, args, { clean: true, env: { OPENSHELL_GATEWAY_ENDPOINT: made.url } });
    const only = (o) => Object.fromEntries(FIELDS.map((f) => [f, o[f]]));
    await ask("sandbox", "create", "--name", NAME, "--from", "registry.example/agent:1", "--label", LABEL, "--detach", "--", "pi", "--print", "--", "- list; the files");
    const listed = async (label) => {
      const page = JSON.parse(await ask("sandbox", "list", "--selector", label, "-o", "json"));
      return { ...page, sandboxes: page.sandboxes.map(only) };
    };
    const { name, labels, spec } = made.asked.CreateSandbox;
    sandbox = {
      created: { name, labels, image: spec.template.image, command: spec.command, waits: "WatchSandbox" in made.asked },
      list: await listed(LABEL),
      "list of none": await listed("xenonet-job=none"),
      get: only(JSON.parse(await ask("sandbox", "get", NAME, "--output", "json"))),
    };
  } finally {
    made.server.forceShutdown();
  }
  return {
    files: {
      "contract/cli.json": commands,
      "contract/sandbox.json": sandbox,
      "contract/gateway.json": {
        // How long create waits without progress before it gives up.
        createSeconds: Number(/--timeout <SECONDS>\n[^\n]*default: (\d+)/.exec(create)?.[1]),
        longestName: Number(/const MAX_ROUTABLE_NAME_LEN: usize = (\d+);/.exec(limits)?.[1]),
      },
    },
    notes: [],
  };
}
