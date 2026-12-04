// The release binary never holds the throwaway mode (docs/design/test-identity.md).
import { test } from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { checkBinary, THROWAWAY_MARKER } from "../scripts/rust-release.mjs";

test("a binary with the throwaway marker is refused, and one without is not", () => {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), "xenonet-release-"));
  const clean = path.join(dir, "xenonet");
  fs.writeFileSync(clean, Buffer.from("an ordinary program"));
  assert.doesNotThrow(() => checkBinary(clean, { home: "/home/nova" }));
  const marked = path.join(dir, "xenonet-marked");
  fs.writeFileSync(marked, Buffer.concat([Buffer.from("a program, "), Buffer.from(THROWAWAY_MARKER)]));
  assert.throws(() => checkBinary(marked, { home: "/home/nova" }), /throwaway mode/);
  fs.rmSync(dir, { recursive: true, force: true });
});
