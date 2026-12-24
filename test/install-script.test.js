// scripts/install.sh against a release of this test's own: small archives
// whose bin/xenonet is a script that notes how it was run, served with their
// SHA256SUMS.txt from this process.
import { test } from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import http from "node:http";
import os from "node:os";
import path from "node:path";
import { createHash } from "node:crypto";
import { execFile, execFileSync } from "node:child_process";
import { fileURLToPath } from "node:url";

const script = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..", "scripts", "install.sh");
const onLinux = { skip: process.platform !== "linux" && "for Linux" };

// Runs the script as `curl … | sh` does. `uname` stands in for the machine's.
async function install(t, { change = () => {}, uname = "x86_64" } = {}) {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), "xenonet-install-sh-"));
  t.after(() => fs.rmSync(dir, { recursive: true, force: true }));
  const at = (...p) => path.join(dir, ...p);
  for (const d of ["release", "bin", "tmp"]) fs.mkdirSync(at(d));
  let sums = "";
  for (const component of ["service", "tools"]) {
    const from = at(component);
    fs.mkdirSync(path.join(from, "bin"), { recursive: true });
    fs.writeFileSync(path.join(from, "bin", "xenonet"), `#!/bin/sh\necho "${component} $*" >> "${at("calls")}"\n[ "$1" = --version ] || echo "said by ${component}"\n`, { mode: 0o755 });
    const file = `XenoNet-${component}-1.2.3-linux-x64.tar.gz`;
    execFileSync("tar", ["-czf", at("release", file), "-C", from, "bin"]);
    sums += `${createHash("sha256").update(fs.readFileSync(at("release", file))).digest("hex")}  ${file}\n`;
  }
  fs.writeFileSync(at("release", "SHA256SUMS.txt"), `${"0".repeat(64)}  XenoNet-tools-1.2.3-win32-x64.tar.gz\n${sums}`);
  change(at("release"));
  fs.writeFileSync(at("bin", "uname"), `#!/bin/sh\n[ "$1" = -m ] && echo ${uname} || echo Linux\n`, { mode: 0o755 });
  const server = http.createServer((req, res) => {
    const file = at("release", path.basename(req.url));
    if (fs.existsSync(file)) res.end(fs.readFileSync(file));
    else res.writeHead(404).end();
  });
  await new Promise((r) => server.listen(0, "127.0.0.1", r));
  t.after(() => server.close());
  const { port } = server.address();
  const env = { ...process.env, PATH: `${at("bin")}:${process.env.PATH}`, TMPDIR: at("tmp"), XENONET_RELEASE_URL: `http://127.0.0.1:${port}`, no_proxy: "127.0.0.1" };
  const ran = await new Promise((r) => {
    const child = execFile("sh", [], { env }, (error, stdout, stderr) => r({ code: error?.code ?? 0, stdout, stderr }));
    child.stdin.end(fs.readFileSync(script));
  });
  const setups = (fs.existsSync(at("calls")) ? fs.readFileSync(at("calls"), "utf8").trim().split("\n") : []).filter((c) => c.includes("setup"));
  return { ...ran, setups, left: fs.readdirSync(at("tmp")) };
}

test("one command checks the Tools and the Service and sets up each, the Tools first", onLinux, async (t) => {
  const r = await install(t);
  assert.equal(r.code, 0, r.stderr);
  assert.deepEqual(r.setups, ["tools setup --json", "service setup"]);
  assert.match(r.stdout, /Downloading XenoNet Tools 1\.2\.3.*Downloading XenoNet Service 1\.2\.3.*said by service/s);
  assert.ok(!r.stdout.includes("said by tools"), "the Service's setup says how both stand");
  assert.deepEqual(r.left, [], "nothing is left in the temporary folder");
});

test("an archive that isn't the release's installs nothing", onLinux, async (t) => {
  const r = await install(t, { change: (release) => fs.appendFileSync(path.join(release, "XenoNet-service-1.2.3-linux-x64.tar.gz"), "x") });
  assert.equal(r.code, 1);
  assert.match(r.stderr, /XenoNet-service-1\.2\.3-linux-x64\.tar\.gz isn't what the release says it is/);
  assert.deepEqual([r.setups, r.left], [[], []]);
});

test("a processor the release has nothing for, and a release that can't be read, are said in words", onLinux, async (t) => {
  const arm = await install(t, { uname: "aarch64" });
  assert.equal(arm.code, 1);
  assert.match(arm.stderr, /no Linux download for this machine's processor \(arm64\)/);
  const none = await install(t, { change: (release) => fs.rmSync(path.join(release, "SHA256SUMS.txt")) });
  assert.equal(none.code, 1);
  assert.match(none.stderr, /couldn't download .*SHA256SUMS\.txt/);
  assert.deepEqual([...arm.setups, ...none.setups], []);
});
