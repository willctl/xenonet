import { test } from "node:test";
import assert from "node:assert/strict";
import path from "node:path";
import { pathKey, onPath } from "../electron/lib/paths.js";

test("macOS paths through /private match their short form", () => {
  assert.equal(pathKey("/private/var/folders/ab/xyz/T/x"), pathKey("/var/folders/ab/xyz/T/x"));
  assert.equal(pathKey("/private/tmp/scratch/"), "/tmp/scratch");
  assert.equal(pathKey("/private/data/x"), "/private/data/x");
});

test("onPath finds the first runnable match", () => {
  const env = { PATH: ["/a", "/b", "/c"].join(path.delimiter) };
  assert.equal(onPath("git", { env, platform: "darwin", canRun: (f) => { if (f !== path.join("/b", "git")) throw new Error(); } }), path.join("/b", "git"));
  assert.equal(onPath("git", { env, platform: "darwin", canRun: () => { throw new Error(); } }), null);
});
