// Actors' token files (electron/lib/token-file.js): on a made-up Windows, a
// token file is made yours alone before it holds the token. The made-up
// tokens are built here, so no file of XenoNet's holds one.
import { test, after } from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { writeTokenFile } from "../electron/lib/token-file.js";
const dirs = [];
after(() => dirs.forEach((d) => fs.rmSync(d, { recursive: true, force: true })));
const TOKEN = `xenonet_actor_${"0a".repeat(32)}`;

// A made-up Windows: whoami says the account's SID, and setting an
// ACL with icacls records what the file held then.
const SID = "S-1-5-21-1111111111-2222222222-3333333333-1001";
function windows() {
  const calls = [];
  const run = (file, args) => {
    calls.push([file, ...args]);
    if (file === "whoami") return `"nova-pc\\nova","${SID}"\r\n`;
    if (file === "icacls") return void calls.at(-1).push(fs.readFileSync(args[0], "utf8"));
    throw new Error(`no ${file} on this made-up machine`);
  };
  return { run, calls };
}
const tempDir = () => {
  const dir = fs.realpathSync(fs.mkdtempSync(path.join(os.tmpdir(), "xenonet-win-token-")));
  dirs.push(dir);
  return dir;
};

test("on Windows, a token file is written new and empty, made yours alone, and only then given the token", () => {
  const dir = tempDir();
  const w = windows();
  const old = path.join(dir, "config", "wren", "xenonet.token");
  fs.mkdirSync(path.dirname(old), { recursive: true });
  fs.writeFileSync(old, "an older file, with entries of its own\n");
  const file = writeTokenFile(old, TOKEN, { platform: "win32", run: w.run, force: true });
  assert.deepEqual(w.calls.find((c) => c[0] === "icacls"), ["icacls", file, "/inheritance:r", "/grant:r", `*${SID}:F`, "/q", ""], "nothing inherited, your account alone, and nothing in it yet");
  assert.equal(fs.readFileSync(file, "utf8"), `${TOKEN}\n`);
  const denied = (cmd, args) => (cmd === "whoami" ? w.run(cmd, args) : assert.fail("icacls: Access is denied."));
  const other = path.join(dir, "other.token");
  assert.throws(() => writeTokenFile(other, TOKEN, { platform: "win32", run: denied }), /couldn't make .* yours alone, so it didn't write the token there/);
  assert.equal(fs.existsSync(other), false, "nor is an empty one left behind");
});
