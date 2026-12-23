// App folders (src/app-folders.js) over made-up answers: what a change sends.
import { test, before, after } from "node:test";
import assert from "node:assert/strict";
import { register } from "node:module";

// The panel's stylesheet, which only Vite loads, is empty here.
register("data:text/javascript," + encodeURIComponent(`export async function load(url, context, next) { return url.endsWith(".css") ? { format: "module", source: "", shortCircuit: true } : next(url, context); }`));
const { createAppFoldersPanel } = await import("../src/app-folders.js");

const realFetch = globalThis.fetch;
let named, sent, refuse;
before(() => {
  globalThis.fetch = async (url, { method = "GET", body } = {}) => {
    const json = (data, ok = true) => ({ ok, json: async () => data });
    if (url === "/api/engine/connect") return json({ roots: named.map((root) => ({ app: "claude", root, entry: { broken: [], changes: [{ state: root === "/h/.claude-a" ? "present" : "missing" }] } })) });
    if (method === "PUT") {
      if (refuse) return json({ error: refuse }, false);
      sent = JSON.parse(body);
      named = sent.roots;
    }
    return json({ apps: [{ app: "claude", name: "Claude Code", roots: [null, ...named].map((root) => ({ root, folder: `${root ?? "/h/.claude"}/projects`, named: root !== null })), candidates: ["/h/.claude-<b>"] }] });
  };
});
after(() => (globalThis.fetch = realFetch));

// The panel, open, with a press of one of its buttons: `kind` on `path`'s row.
async function opened() {
  const said = [];
  const els = {};
  const heard = {};
  const el = (sel) => (els[sel] ??= { innerHTML: "", addEventListener: (type, fn) => (heard[type] = fn) });
  const panel = { isConnected: true, querySelector: el, querySelectorAll: () => [] };
  const p = createAppFoldersPanel({ modals: { open: () => panel }, sfx() {}, toast: (...a) => said.push(a), onConnect() {} });
  await p.open();
  const press = async (kind, path) => {
    const row = { dataset: { afApp: "claude", afPath: path } };
    const button = { matches: (s) => s === `[data-af-${kind}]`, closest: (s) => (s === "[data-af-app]" ? row : button) };
    heard.click({ target: button });
    await new Promise((r) => setTimeout(r, 5));
  };
  return { press, said, html: () => el(".m-body").innerHTML, line: () => el("[data-af-said]").innerHTML };
}

test("a change keeps the folders named elsewhere since the panel opened", async () => {
  named = ["/h/.claude-a"];
  refuse = null;
  const p = await opened();
  named = ["/h/.claude-a", "/h/.claude-b"];
  await p.press("found", "/h/.claude-c");
  assert.deepEqual(sent, { app: "claude", roots: ["/h/.claude-a", "/h/.claude-b", "/h/.claude-c"] });
  await p.press("remove", "/h/.claude-a");
  assert.deepEqual(sent.roots, ["/h/.claude-b", "/h/.claude-c"]);
});

test("Add and Remove are marked yours, a folder to connect says so, and a refusal is said", async () => {
  named = ["/h/.claude-a", "/h/.claude-b"];
  const p = await opened();
  const html = p.html();
  assert.equal(html.match(/data-af-(add|found|remove) data-yours/g).length, html.match(/data-af-(add|found|remove)\b/g).length);
  assert.equal(html.match(/data-af-connect/g).length, 1, "only the one that isn't connected");
  assert.doesNotMatch(html, /<b>/);
  refuse = "/h/.claude-c doesn't exist";
  await p.press("found", "/h/.claude-c");
  assert.match(p.line(), /claude-c doesn/);
  assert.deepEqual(named, ["/h/.claude-a", "/h/.claude-b"]);
});
