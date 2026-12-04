// No program that picks the xenonet binary to run takes one that holds the
// throwaway mode (docs/design/test-identity.md).
import { test } from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { THROWAWAY_MARKER, holdsThrowaway } from "../electron/lib/throwaway-marker.js";
import { rustBinary } from "../electron/service-runtime.js";
import { builtBinary } from "../scripts/xenonet.mjs";
import { refuseThrowaway } from "../scripts/rust-release.mjs";

test("the marker is the one the Rust mode carries", () => {
  const rust = fs.readFileSync(new URL("../crates/xenonet-service/src/throwaway.rs", import.meta.url), "utf8");
  assert.ok(rust.includes(`pub const MARKER: &str = "${THROWAWAY_MARKER}";`));
});

test("a file is told by its bytes", () => {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), "xenonet-pick-"));
  const plain = path.join(dir, "plain");
  const marked = path.join(dir, "marked");
  fs.writeFileSync(plain, "a program");
  fs.writeFileSync(marked, `a program ${THROWAWAY_MARKER}`);
  assert.equal(holdsThrowaway(plain), false);
  assert.equal(holdsThrowaway(marked), true);
  assert.equal(holdsThrowaway(path.join(dir, "missing")), false);
  assert.doesNotThrow(() => refuseThrowaway(plain));
  assert.throws(() => refuseThrowaway(marked), /throwaway mode/);
  fs.rmSync(dir, { recursive: true, force: true });
});

test("Desktop's picker skips a newer build that holds the mode and takes the other", () => {
  const root = "/src/xenonet";
  const debug = path.join(root, "target", "debug", "xenonet");
  const release = path.join(root, "target", "release", "xenonet");
  const have = { [debug]: 9, [release]: 1 };
  const stat = (f) => {
    if (!(f in have)) throw Object.assign(new Error("ENOENT"), { code: "ENOENT" });
    return { isFile: () => true, mtimeMs: have[f] };
  };
  assert.equal(rustBinary({ env: {}, root, platform: "darwin", stat, holds: () => false }), debug, "newer wins when it's clean");
  assert.equal(rustBinary({ env: {}, root, platform: "darwin", stat, holds: (f) => f === debug }), release);
  assert.equal(rustBinary({ env: {}, root, platform: "darwin", stat, holds: () => true }), null, "nothing clean, nothing run");
});

test("the MCP launcher's picker does the same", () => {
  const dir = "/src/xenonet";
  const debug = path.join(dir, "target", "debug", "xenonet");
  const release = path.join(dir, "target", "release", "xenonet");
  const times = { [debug]: 9, [release]: 1 };
  const pick = (holds) => builtBinary({ dir, platform: "linux", exists: (f) => f in times, mtime: (f) => times[f], holds });
  assert.equal(pick(() => false), debug);
  assert.equal(pick((f) => f === debug), release);
  assert.equal(pick(() => true), null);
});

test("a build that left the mode in xenonet is refused and the file removed", async () => {
  const { buildBinary } = await import("../scripts/rust-bin.mjs");
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), "xenonet-bin-"));
  const name = process.platform === "win32" ? "xenonet.exe" : "xenonet";
  const file = path.join(dir, "target", "debug", name);
  const write = (text) => () => {
    fs.mkdirSync(path.dirname(file), { recursive: true });
    fs.writeFileSync(file, text);
  };
  assert.equal(buildBinary({ dir, build: write("a program") }), file);
  assert.throws(() => buildBinary({ dir, build: write(THROWAWAY_MARKER) }), /throwaway mode/);
  assert.equal(fs.existsSync(file), false, "not left for the next thing that looks");
  fs.rmSync(dir, { recursive: true, force: true });
});
