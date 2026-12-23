// What a run in a cell made, drawn in the page (src/cell-run.js): the file
// names, the last message, the denials and the diff are the cell's own
// text, so every one is set as text and none is ever read as markup.
import { test } from "node:test";
import assert from "node:assert/strict";
import { drawRun, drawDiff, signLine } from "../src/cell-run.js";

// A made-up document that keeps every element made, and fails on any
// attempt to give an element markup.
function fakeDoc() {
  const made = [];
  const node = (tag) => {
    const el = {
      tag,
      children: [],
      attrs: {},
      dataset: {},
      style: {},
      classList: { add() {}, remove() {}, toggle() {} },
      listeners: {},
      append(...c) {
        this.children.push(...c);
      },
      appendChild(c) {
        this.children.push(c);
        return c;
      },
      replaceChildren(...c) {
        this.children = c;
      },
      setAttribute(k, v) {
        this.attrs[k] = String(v);
      },
      addEventListener(type, fn) {
        this.listeners[type] = fn;
      },
      set innerHTML(v) {
        throw new Error(`innerHTML was set: ${v}`);
      },
      set outerHTML(v) {
        throw new Error(`outerHTML was set: ${v}`);
      },
      insertAdjacentHTML(_where, v) {
        throw new Error(`insertAdjacentHTML was called: ${v}`);
      },
      set textContent(v) {
        this._text = String(v);
        this.children = [];
      },
      get textContent() {
        return (this._text ?? "") + this.children.map((c) => (typeof c === "string" ? c : (c.textContent ?? c.text ?? ""))).join("");
      },
    };
    made.push(el);
    return el;
  };
  return { made, createElement: node, createTextNode: (text) => ({ text, textContent: text }) };
}

const EVIL = "<img src=x onerror=alert(1)>";

const run = () => ({
  id: "cell_0190d3e0-0000-7000-8000-00000000f001",
  state: "finished",
  prompt: `tidy atlas ${EVIL}`,
  last: `Done. ${EVIL}`,
  denied: [{ tool_name: `Bash ${EVIL}`, tool_input: { command: `curl ${EVIL}` } }],
  changes: { added: [`${EVIL}.md`], changed: ["src/lib.rs"], removed: ["old.txt"] },
});

test("a file named like an image tag is drawn as text, and no element is made from it", () => {
  const doc = fakeDoc();
  const root = doc.createElement("div");
  drawRun(doc, root, run(), { act: () => {} });
  assert.ok(!doc.made.some((e) => e.tag === "img"), "no img element was made");
  assert.ok(root.textContent.includes(`${EVIL}.md`), "the name is in the text of the panel");
  assert.ok(root.textContent.includes(`Done. ${EVIL}`), "so is the message");
  assert.ok(root.textContent.includes(`Bash ${EVIL}`), "and the denial");
});

test("the diff's text and file names are text too", () => {
  const doc = fakeDoc();
  const root = doc.createElement("div");
  drawDiff(doc, root, [{ path: `${EVIL}.md`, kind: "added", binary: false, bytes: 3, text: `+${EVIL}\n+x\n` }]);
  assert.ok(!doc.made.some((e) => e.tag === "img" || e.tag === "script"));
  assert.ok(root.textContent.includes(`+${EVIL}`) && root.textContent.includes(`${EVIL}.md`));
});

test("apply and discard are buttons that ask for the person's go-ahead before they act", () => {
  const doc = fakeDoc();
  const root = doc.createElement("div");
  const acted = [];
  // The diff is open and drawn in full: only then is there an Apply to press.
  const view = { diffOpen: true, files: [{ path: "a.txt", kind: "changed", binary: false, bytes: 3, hidden: false, text: "+x\n" }], more: 0, digest: "0123456789abcdef0123456789abcdef" };
  drawRun(doc, root, run(), { view, act: (what) => acted.push(what) });
  const buttons = doc.made.filter((e) => e.tag === "button");
  const by = (name) => buttons.find((b) => b.dataset.cellAction === name);
  assert.ok(by("diff") && by("apply") && by("discard"), buttons.map((b) => b.textContent).join("|"));
  by("apply").listeners.click();
  assert.deepEqual(acted, [], "a click on Apply only asks");
  const confirm = doc.made.filter((e) => e.tag === "button").find((b) => b.dataset.cellAction === "apply-confirm");
  assert.ok(confirm, "and then there is a confirming button");
  confirm.listeners.click();
  assert.deepEqual(acted, ["apply"]);
});

test("a run that is still going has no apply to press", () => {
  const doc = fakeDoc();
  const root = doc.createElement("div");
  drawRun(doc, root, { ...run(), state: "running", changes: undefined }, { act: () => {} });
  assert.ok(!doc.made.some((e) => e.tag === "button" && ["apply", "diff"].includes(e.dataset.cellAction)));
});

test("a text file whose change the diff can't show is written only by its own button, which names it", () => {
  const doc = fakeDoc();
  const root = doc.createElement("div");
  const acted = [];
  const view = { said: { done: false, wrote: [], removed: [], refused: [], hidden: ["notes.txt", `${EVIL}.txt`] } };
  drawRun(doc, root, run(), { view, act: (what) => acted.push(what) });
  const more = doc.made.find((e) => e.tag === "button" && e.dataset.cellAction === "apply-hidden");
  assert.ok(more && more.dataset.yours !== undefined, "a button of its own, marked yours");
  assert.ok(more.title.includes("notes.txt") && more.title.includes(`${EVIL}.txt`), more.title);
  assert.ok(root.textContent.includes("notes.txt") && root.textContent.includes("can't be shown in the diff"));
  assert.deepEqual(acted, []);
  more.listeners.click();
  assert.deepEqual(acted, ["apply-hidden"]);
  assert.ok(!doc.made.some((e) => e.tag === "img"));
});

test("a diff marks a file whose change it can't show", () => {
  const doc = fakeDoc();
  const root = doc.createElement("div");
  drawDiff(doc, root, [{ path: "a.txt", kind: "changed", binary: true, bytes: 3, hidden: true, text: "binary, 3 bytes" }]);
  assert.ok(root.textContent.includes("change not shown"), root.textContent);
});

test("a diff longer than the list the service sends says how many files are not listed", () => {
  const doc = fakeDoc();
  const root = doc.createElement("div");
  const view = { diffOpen: true, files: [{ path: "a.txt", kind: "changed", binary: false, bytes: 3, hidden: false, text: "+x" }], more: 12 };
  drawRun(doc, root, run(), { view, act: () => {} });
  assert.ok(root.textContent.includes("12 more files are not listed") && root.textContent.includes("not applied"), root.textContent);
});

test("an apply that wrote everything but could not do one thing does not say the rest was applied", () => {
  const doc = fakeDoc();
  const root = doc.createElement("div");
  const view = { said: { done: true, wrote: ["a.txt"], removed: [], refused: [{ path: "old.txt", why: "could not be removed", held: false }] } };
  drawRun(doc, root, run(), { view, act: () => {} });
  assert.ok(!root.textContent.includes("The rest was applied"), root.textContent);
  assert.ok(root.textContent.includes("not everything"));
});

test("while a request is in flight, Apply and Discard can't be pressed again", () => {
  for (const confirming of [null, "apply", "discard"]) {
    const doc = fakeDoc();
    const root = doc.createElement("div");
    drawRun(doc, root, run(), { view: { busy: true, confirming }, act: () => {} });
    const buttons = doc.made.filter((e) => e.tag === "button" && /^(apply|apply-confirm|discard|discard-confirm|apply-rest|apply-hidden)$/.test(e.dataset.cellAction));
    assert.ok(buttons.length > 0, `some button is drawn when confirming ${confirming}`);
    assert.ok(buttons.every((b) => b.disabled === true), `${buttons.map((b) => `${b.dataset.cellAction}:${b.disabled}`)}`);
  }
  const doc = fakeDoc();
  const root = doc.createElement("div");
  drawRun(doc, root, run(), { view: { said: { done: false, refused: [{ path: "CLAUDE.md", why: "is config", held: true }] }, busy: true }, act: () => {} });
  const rest = doc.made.find((e) => e.tag === "button" && e.dataset.cellAction === "apply-rest");
  assert.ok(rest && rest.disabled === true);
});

test("an apply that could not put everything back says which files and where the originals are", () => {
  const doc = fakeDoc();
  const root = doc.createElement("div");
  const view = { said: { done: false, wrote: ["a.txt"], removed: [], refused: [], partial: [`a.txt: could not be put back (x); the original is kept as .xenonet-apply-bak-${EVIL}`], leftover: [] } };
  drawRun(doc, root, run(), { view, act: () => {} });
  assert.ok(root.textContent.includes("the original is kept as .xenonet-apply-bak-") && root.textContent.includes("could not be put back"), root.textContent);
  assert.ok(!root.textContent.includes("Nothing was written to your folder"), "it is not true here");
  assert.ok(!doc.made.some((e) => e.tag === "img"));
});

const small = [{ path: "a.txt", kind: "changed", binary: false, bytes: 3, hidden: false, text: "--- a/a.txt\n+++ b/a.txt\n@@ -1,1 +1,1 @@\n-a\n+b\n" }];
const DIGEST = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
const draw = (view) => {
  const doc = fakeDoc();
  const root = doc.createElement("div");
  drawRun(doc, root, run(), { view, act: () => {} });
  const button = (name) => doc.made.find((e) => e.tag === "button" && e.dataset.cellAction === name);
  return { root, button, text: root.textContent };
};

test("the page offers Apply only for a diff it drew whole, and sends that diff's digest", () => {
  const view = { diffOpen: true, files: small, more: 0, digest: DIGEST };
  const { button } = draw(view);
  assert.ok(button("apply") && button("apply").disabled !== true, "Apply is there");
  assert.equal(view.seen, DIGEST, "the digest of the diff it drew is what an apply sends");
});

test("a diff longer than the page draws is not applied from the page: it says to use the command", () => {
  const long = [{ ...small[0], text: `${"+line\n".repeat(2500)}` }];
  const doc = fakeDoc();
  assert.deepEqual(drawDiff(doc, doc.createElement("div"), long), { truncated: true });
  assert.deepEqual(drawDiff(doc, doc.createElement("div"), small), { truncated: false });
  const view = { diffOpen: true, files: long, more: 0, digest: DIGEST };
  const { button, text } = draw(view);
  assert.equal(button("apply"), undefined, "no Apply");
  assert.equal(button("apply-confirm"), undefined);
  assert.equal(view.seen ?? null, null, "nothing to send");
  assert.ok(text.includes("longer than this page shows") && text.includes(`xenonet cells diff ${run().id}`) && text.includes("--seen"), text);
});

test("with no diff drawn yet, Apply is there but can't be pressed, and there is no digest to send", () => {
  for (const view of [{}, { diffOpen: true, files: null }]) {
    const { button } = draw(view);
    assert.ok(button("apply") && button("apply").disabled === true, JSON.stringify(view));
    assert.equal(view.seen ?? null, null);
  }
});

test("a diff with files is not followed by No change", () => {
  assert.ok(!draw({ diffOpen: true, files: small, more: 0, digest: DIGEST }).text.includes("No change."));
  assert.ok(draw({ diffOpen: true, files: [], more: 0, digest: DIGEST }).text.includes("No change."));
});

test("the diff shows an invisible character as the escape the service wrote, and each line is its own bidi island", async () => {
  const doc = fakeDoc();
  const root = doc.createElement("div");
  drawDiff(doc, root, [{ path: "a.js", kind: "changed", binary: false, bytes: 40, hidden: false, text: "+const { timeout,\\u{3164} } = req.query;\n" }]);
  assert.ok(root.textContent.includes("+const { timeout,\\u{3164} } = req.query;"), "the escape is drawn, not the character");
  assert.ok(!root.textContent.includes("ㅤ"));
  // What is drawn is text; how it is laid out is the stylesheet's, which keeps a line's direction
  // and combining marks from spilling into the lines around it.
  const { readFileSync } = await import("node:fs");
  const css = readFileSync(new URL("../src/style.css", import.meta.url), "utf8");
  const rule = (selector) => {
    const at = css.indexOf(`${selector} {`);
    assert.ok(at >= 0, `${selector} has a rule`);
    return css.slice(at, css.indexOf("}", at));
  };
  const block = rule(".insp-cell .cell-diff");
  assert.match(block, /direction:\s*ltr/, "the block reads left to right whatever its text holds");
  const line = rule(".insp-cell .cell-line");
  assert.match(line, /unicode-bidi:\s*isolate/, "each line is isolated from the ones around it");
  assert.match(line, /overflow:\s*hidden/, "a run of combining marks is clipped to its line");
  assert.match(line, /min-height:\s*\d+(\.\d+)?px/, "a line is at least a row, and the clip is the line's own box");
  assert.match(line, /white-space:\s*pre-wrap/, "a long line wraps, so nothing to its right is hidden");
});

const rule = async (selector) => {
  const { readFileSync } = await import("node:fs");
  const css = readFileSync(new URL("../src/style.css", import.meta.url), "utf8");
  const at = css.indexOf(`${selector} {`);
  assert.ok(at >= 0, `${selector} has a rule`);
  return css.slice(at, css.indexOf("}", at));
};
const diffLines = (doc) => doc.made.filter((e) => e.className?.startsWith("cell-line"));

test("a long line wraps inside its own box, with a hanging indent, instead of hiding what is to the right", async () => {
  const line = await rule(".insp-cell .cell-line");
  assert.match(line, /white-space:\s*pre-wrap/, "a line wraps");
  assert.match(line, /overflow-wrap:\s*anywhere/, "even a word with no break in it");
  assert.match(line, /min-height:\s*\d+(\.\d+)?px/, "a line is at least a row tall and as tall as its rows");
  assert.doesNotMatch(line, /(^|[\s;])height:\s*\d/, "no fixed height");
  assert.doesNotMatch(line, /max-content/, "it is as wide as the block, not as its text");
  assert.match(line, /overflow:\s*hidden|contain:\s*paint/, "still clipped to its own box");
  assert.match(line, /padding-left:\s*1ch/);
  assert.match(line, /text-indent:\s*-1ch/, "a continued row is indented under the first");
  assert.match(await rule(".insp-cell .cell-diff"), /white-space:\s*pre-wrap/);
});

test("trailing spaces and tabs of a diff line are marked, and a tab is drawn as one", async () => {
  const doc = fakeDoc();
  drawDiff(doc, doc.createElement("div"), [{ path: "a.js", kind: "changed", hidden: false, text: "+a\tb \t  \n+plain\n \n+  \n" }]);
  const [tabbed, plain, blank, spaces] = diffLines(doc);
  const marks = (l, cls) => l.children.filter((c) => c.className === cls).map((c) => c.textContent);
  assert.deepEqual(marks(tabbed, "cell-tab"), ["\t"], "a tab inside the text");
  assert.deepEqual(marks(tabbed, "cell-trail"), [" \t  "], "the spaces and tabs at the end");
  assert.equal(tabbed.textContent, "+a\tb \t  ", "and the text is still all of it");
  assert.deepEqual([marks(plain, "cell-trail"), marks(blank, "cell-trail")], [[], []], "nothing marked where there is no trailing whitespace");
  assert.deepEqual(marks(spaces, "cell-trail"), ["  "], "a line of only spaces is all trailing");
  assert.equal(spaces.textContent, "+  ");
  const css = await rule(".insp-cell .cell-trail");
  assert.match(css, /background/);
  assert.match(await rule(".insp-cell .cell-tab"), /background|box-shadow|border/);
  assert.match(await rule(".insp-cell .cell-diff"), /tab-size:\s*\d/);
});

test("++ and -- lines are file headers only before the file's first hunk", () => {
  const doc = fakeDoc();
  const text = "--- a/x.c\n+++ b/x.c\n@@ -1,2 +1,2 @@\n+++i;\n---j;\n+k\n-l\n";
  drawDiff(doc, doc.createElement("div"), [{ path: "x.c", kind: "changed", hidden: false, text }]);
  const got = diffLines(doc).map((l) => [l.textContent.trim(), l.className.replace("cell-line", "").trim()]).filter(([t]) => t);
  assert.deepEqual(got, [
    ["--- a/x.c", ""],
    ["+++ b/x.c", ""],
    ["@@ -1,2 +1,2 @@", "hunk"],
    ["+++i;", "add"],
    ["---j;", "del"],
    ["+k", "add"],
    ["-l", "del"],
  ]);
});

test("each part of a path is its own isolated element, in the file list and in the diff head", async () => {
  const path = "src/אב/app.js";
  const parts = (root) => root.made?.filter((e) => e.className === "path-part") ?? [];
  const doc = fakeDoc();
  const root = doc.createElement("div");
  drawRun(doc, root, { ...run(), changes: { added: [path], changed: [], removed: [] } }, { act: () => {} });
  const list = doc.made.filter((e) => e.className === "path-part").map((e) => e.textContent);
  assert.deepEqual(list, ["src", "אב", "app.js"]);
  const code = doc.made.find((e) => e.tag === "code");
  assert.equal(code.textContent, path, "the path reads as it is");
  const d2 = fakeDoc();
  drawDiff(d2, d2.createElement("div"), [{ path, kind: "added", hidden: false, text: "+x\n" }]);
  assert.deepEqual(d2.made.filter((e) => e.className === "path-part").map((e) => e.textContent), ["src", "אב", "app.js"]);
  assert.equal(parts(doc).length, 3);
  assert.match(await rule(".insp-cell .path-part"), /unicode-bidi:\s*isolate/);
});

test("what a run reached for is said in a sentence each, as text, and a run with none says nothing of it", () => {
  const sign = (count, stopped, words = "wrote outside its folder") => ({ code: "outside-write", words, count, stopped });
  assert.equal(signLine(sign(1, 0)), "It wrote outside its folder: once.");
  assert.equal(signLine(sign(1, 1)), "It wrote outside its folder: once, which failed or was refused.");
  assert.equal(signLine(sign(3, 3)), "It wrote outside its folder: 3 times, all failed or refused.");
  assert.equal(signLine(sign(3, 1)), "It wrote outside its folder: 3 times, 1 of them failed or refused.");
  const doc = fakeDoc();
  const root = doc.createElement("div");
  drawRun(doc, root, { ...run(), signs: [sign(2, 0, EVIL)] }, { act: () => {} });
  assert.match(root.textContent, /Worth a look/);
  assert.ok(root.textContent.includes(`It ${EVIL}: 2 times.`));
  const quiet = fakeDoc();
  const none = quiet.createElement("div");
  drawRun(quiet, none, { ...run(), signs: [] }, { act: () => {} });
  assert.doesNotMatch(none.textContent, /Worth a look/);
});
