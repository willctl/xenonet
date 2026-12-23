// The app registry (src/shared/apps.js): each app once, the Rust's copy
// current, and which apps a question can go to.
import { test } from "node:test";
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { APPS, askedOr } from "../src/shared/apps.js";

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");

test("the registry names each app once", () => {
  assert.equal(new Set(APPS.map((a) => a.id)).size, APPS.length, "each id once");
});

test("the Rust's copy of the registry is current: node scripts/apps.mjs writes it", () => {
  execFileSync(process.execPath, ["scripts/apps.mjs", "--check"], { cwd: root, stdio: "pipe" });
});

test("where an app is asked a question or handed a session, any but Claude Code and Codex is refused, and none given is the default", () => {
  // Asking and handing off take Claude Code and Codex alone: Grok Build is
  // tailed, but XenoNet doesn't ask it or hand a session to it.
  for (const [given, fallback, read] of [
    [undefined, "codex", "codex"],
    ["", "claude", "claude"],
    ["claude", "codex", "claude"],
    ["codex", "claude", "codex"],
    ["grok", "codex", null],
    ["toString", "codex", null],
    [5, "claude", null],
  ]) assert.equal(askedOr(given, fallback), read, String(given));
});
