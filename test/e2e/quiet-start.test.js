// End to end: Desktop asks no other computer for anything by starting. The
// proxy here stands in for the internet and counts what Chromium asks it for
// (loopback goes past it); docs/guide/privacy.md lists what XenoNet itself
// sends. Drawing one icon starts Electron, its session and a window, with no
// service.
import { test } from "node:test";
import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import fs from "node:fs";
import http from "node:http";
import { createRequire } from "node:module";
import os from "node:os";
import path from "node:path";
import { limit } from "../harness/software.js";

test("starting Desktop sends nothing to the internet", { timeout: limit(60000) }, async (t) => {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), "xenonet-quiet-"));
  const asked = new Set();
  const proxy = http.createServer((req, res) => { asked.add(req.url); res.writeHead(502).end(); });
  proxy.on("connect", (req, socket) => { asked.add(req.url); socket.end("HTTP/1.1 502 Bad Gateway\r\n\r\n"); });
  await new Promise((resolve) => proxy.listen(0, "127.0.0.1", resolve));
  t.after(() => {
    proxy.closeAllConnections();
    proxy.close();
    fs.rmSync(dir, { recursive: true, force: true, maxRetries: 10 });
  });
  const icon = path.join(dir, "icon.png");
  const child = spawn(createRequire(import.meta.url)("electron"), [process.cwd(), "--make-icon", icon, `--proxy-server=http://127.0.0.1:${proxy.address().port}`], {
    env: { ...process.env, XENONET_INSTANCE: "test", XENONET_TEST_PROFILE: path.join(dir, "profile") },
    stdio: "ignore",
    windowsHide: true,
  });
  const code = await new Promise((resolve, reject) => child.on("error", reject).on("exit", resolve));
  assert.equal(code, 0);
  assert.ok(fs.statSync(icon).size > 0);
  assert.deepEqual([...asked], []);
});
