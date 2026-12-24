// The page and the release scripts against the libraries installed:
// integrations/web-libs/contract/ holds the names and inner parts XenoNet
// relies on, and an upgrade that moves one fails here, by name.
import test from "node:test";
import assert from "node:assert/strict";
import { execFile } from "node:child_process";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";
import zlib from "node:zlib";
import * as tar from "tar";
import { USES, read } from "../integrations/web-libs/probe.mjs";

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const run = (cmd, args, { cwd, timeout }) => new Promise((resolve) => execFile(cmd, args, { cwd, timeout, windowsHide: true }, (err, stdout, stderr) => resolve({ code: err ? (err.code ?? 1) : 0, stdout, stderr })));

function sources(dir) {
  return fs.readdirSync(path.join(root, dir), { withFileTypes: true }).flatMap((e) => (e.isDirectory() ? sources(`${dir}/${e.name}`) : /\.m?js$/.test(e.name) ? [`${dir}/${e.name}`] : []));
}

test("every library name the code imports is in the contract", () => {
  const missing = new Set();
  const known = new Set([...Object.keys(USES.imports), "three", "@xterm/xterm", ...Object.keys(USES.addons).map((n) => `@xterm/${n}`), ...USES.styles]);
  for (const file of [...sources("src"), ...sources("scripts"), "vite.config.js", "electron/desktop-server.js"]) {
    const code = fs.readFileSync(path.join(root, file), "utf8");
    for (const [, name] of code.matchAll(/\bTHREE\.([A-Za-z0-9_]+)/g)) if (!USES.three.includes(name)) missing.add(`${file}: THREE.${name}`);
    for (const [, from] of code.matchAll(/^import (?:[^"]*? from )?"([^"./][^"]*)";/gm)) if (!from.startsWith("node:") && from !== "electron" && !known.has(from)) missing.add(`${file}: ${from}`);
  }
  assert.deepEqual([...missing], [], "add these to USES in integrations/web-libs/probe.mjs, then record the contract again");
});

test("the installed libraries have what the contract says", async () => {
  const now = await read({ dir: root, run });
  for (const [file, is] of Object.entries(now)) assert.deepEqual(is, JSON.parse(fs.readFileSync(path.join(root, "integrations/web-libs", file), "utf8")), file);
  const gone = [];
  const walk = (value, at) => {
    if (value === null || value === false || value === "undefined" || (typeof value === "string" && value.startsWith("deprecated:"))) gone.push(at);
    else if (typeof value === "object") for (const [k, v] of Object.entries(value)) walk(v, `${at} ${k}`);
  };
  walk(now, "");
  assert.deepEqual(gone, []);
});

// scripts/component-build.mjs packs a component this way. What's in the
// archive is only what the release says: no owner, no time, the program's
// mode kept, and the same bytes for the same files.
test("a component's archive holds its files with a fixed time, no owner and the program's mode", { skip: process.platform === "win32" }, async (t) => {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), "xenonet-tar-"));
  t.after(() => fs.rmSync(dir, { recursive: true, force: true }));
  const long = `${"d".repeat(60)}/${"f".repeat(60)}.txt`;
  fs.mkdirSync(path.join(dir, "in", "bin"), { recursive: true });
  fs.mkdirSync(path.join(dir, "in", path.dirname(long)));
  fs.writeFileSync(path.join(dir, "in", "bin", "xenonet"), "#!/bin/sh\n", { mode: 0o755 });
  fs.writeFileSync(path.join(dir, "in", long), "long");
  const pack = async (name) => {
    const file = path.join(dir, name);
    await tar.c({ file, cwd: path.join(dir, "in"), gzip: { level: 9 }, portable: true, mtime: new Date(0), noMtime: false }, ["bin", long.split("/")[0]]);
    return fs.readFileSync(file);
  };
  const one = await pack("one.tar.gz");
  fs.utimesSync(path.join(dir, "in", "bin", "xenonet"), new Date(), new Date());
  assert.deepEqual(one, await pack("two.tar.gz"));
  const bytes = zlib.gunzipSync(one);
  const entries = [];
  for (let at = 0; at + 512 <= bytes.length && bytes[at]; ) {
    const field = (from, size) => bytes.subarray(at + from, at + from + size).toString("latin1").replace(/\0.*$/s, "").trim();
    const size = parseInt(field(124, 12), 8) || 0;
    entries.push({ name: [field(345, 155), field(0, 100)].filter(Boolean).join("/"), mode: parseInt(field(100, 8), 8), uid: field(108, 8), mtime: field(136, 12), type: field(156, 1) || "0" });
    at += 512 + Math.ceil(size / 512) * 512;
  }
  const program = entries.find((e) => e.name === "bin/xenonet");
  assert.equal(program.mode & 0o777, 0o755);
  assert.equal(parseInt(program.mtime, 8), 0);
  assert.ok(entries.some((e) => e.name === long), "a long path fits the plain header");
  assert.deepEqual(entries.filter((e) => !"05".includes(e.type)), [], "files and folders only");
  assert.ok(entries.every((e) => !e.uid || parseInt(e.uid, 8) === 0), JSON.stringify(entries));
});
