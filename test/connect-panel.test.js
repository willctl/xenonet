// The connect panel (src/connect.js) over a made-up answer: what it shows of
// each app and of the folders you named for it, and when it says Connected.
import { test, before, after } from "node:test";
import assert from "node:assert/strict";
import { createConnectPanel } from "../src/connect.js";

const realFetch = globalThis.fetch;
let answer;
before(() => (globalThis.fetch = async () => ({ ok: true, json: async () => answer })));
after(() => (globalThis.fetch = realFetch));

const change = (id, state, more = {}) => ({ id, what: `The ${id}`, where: "settings", state, detail: "", ...more });
const entry = (app, name, changes, more = {}) => ({ app, name, cli: `/bin/${app}`, installed: true, changes, notes: [], broken: [], ...more });

async function shown(preview) {
  answer = { port: 47840, demo: false, ...preview };
  const body = { innerHTML: "" };
  const panel = { querySelector: () => body, addEventListener() {} };
  await createConnectPanel({ modals: { open: () => panel }, toast() {}, sfx() {} }).open();
  return body.innerHTML;
}

test("a folder you named shows under its app, and is one more thing to connect", async () => {
  const claude = entry("claude", "Claude Code", [change("mcp", "present"), change("hooks", "present")]);
  const work = (state) => ({ app: "claude", root: "/h/.claude-work", entry: entry("claude", "Claude Code in ~/.claude-work", [change("mcp", state)]) });
  const absent = entry("codex", "Codex", [change("hooks", "missing")], { installed: false });
  const open = await shown({ apps: [claude, absent], roots: [work("missing")] });
  assert.match(open, /Claude Code in ~\/\.claude-work/);
  assert.match(open, />Update</);
  assert.doesNotMatch(open, /Codex/, "an app that isn't here");
  assert.match(await shown({ apps: [claude], roots: [work("present")] }), /disabled>Connected</);
});

test("with no app on this computer, it says which it works with, and there's nothing to connect", async () => {
  const absent = (app, name) => entry(app, name, [change("hooks", "missing")], { cli: null, installed: false });
  const html = await shown({ apps: [absent("claude", "Claude Code"), absent("codex", "Codex"), absent("grok", "Grok Build")] });
  assert.match(html, /works with Claude Code, Codex and Grok Build, and none of them is on this computer yet/);
  assert.match(html, /disabled>Connect</);
});

test("what needs a command that isn't here doesn't hold Connected back; settings that can't be read do", async () => {
  const codex = entry("codex", "Codex", [change("mcp", "missing", { needs: "codex" }), change("hooks", "present")], { cli: null });
  const html = await shown({ apps: [codex] });
  assert.match(html, /needs the codex command/);
  assert.match(html, /disabled>Connected</);
  const why = "~/.claude/settings.json isn't valid JSON (line 1, column 3), so XenoNet leaves it alone";
  const broken = await shown({ apps: [entry("claude", "Claude Code", [], { broken: [why] })] });
  assert.match(broken, /isn&#39;t valid JSON|isn't valid JSON/);
  assert.match(broken, /data-yours >Connect</);
});
