// scripts/cursor/hook.mjs, run as Cursor runs it: what it keeps of a hook's
// input, and that nothing makes it fail the agent.
import test from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { spawnSync } from "node:child_process";
import { fileURLToPath } from "node:url";

const HOOK = fileURLToPath(new URL("../scripts/cursor/hook.mjs", import.meta.url));
const dir = fs.mkdtempSync(path.join(os.tmpdir(), "xenonet-cursor-hook-"));
test.after(() => fs.rmSync(dir, { recursive: true, force: true }));

let n = 0;
function hook(stdin) {
  const file = path.join(dir, `${++n}/events.ndjson`);
  const p = spawnSync(process.execPath, [HOOK, file], { input: stdin, encoding: "utf8" });
  assert.deepEqual([p.status, p.stdout], [0, "{}\n"]);
  return fs.existsSync(file) ? fs.readFileSync(file, "utf8").trim().split("\n").map((l) => JSON.parse(l)) : [];
}

// Every field Cursor's agent gave, from the recorded contract.
const INPUT = JSON.parse(fs.readFileSync(new URL("../integrations/cursor/contract/hook-input.json", import.meta.url)));
const VALUES = { string: "secret", number: 7, boolean: true, null: null, array: ["secret"], object: { a: "secret" } };
const input = (event) => ({ ...Object.fromEntries(Object.entries(INPUT[event]).map(([k, t]) => [k, VALUES[t]])), hook_event_name: event });

test("it keeps ids, folders, the file and how it ended, and nothing else", () => {
  const keys = (event) => Object.keys(hook(JSON.stringify(input(event)))[0]).sort();
  const common = ["at", "conversation_id", "cursor_version", "hook_event_name", "session_id", "workspace_roots"];
  assert.deepEqual(keys("sessionStart"), common);
  assert.deepEqual(keys("afterFileEdit"), [...common, "file_path"].sort());
  assert.deepEqual(keys("subagentStop"), [...common, "parent_conversation_id", "child_conversation_id", "status"].sort());
  assert.deepEqual(keys("sessionEnd"), [...common, "reason"].sort());
  assert.deepEqual(hook(JSON.stringify(input("beforeSubmitPrompt"))), [], "a prompt is never written down");
});

test("it reads an input that starts with a byte order mark, and passes over one that isn't JSON", () => {
  assert.equal(hook("\uFEFF" + JSON.stringify(input("sessionStart"))).length, 1);
  assert.deepEqual(hook("not json"), []);
  assert.deepEqual(hook(""), []);
});
