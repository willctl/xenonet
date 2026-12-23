// Redrawing a panel in place (src/reconcile.js), on a small stand-in for the
// page's elements: what didn't change stays the same element and isn't
// written, and nothing moves while the pointer is pressed in it.
import { test, mock } from "node:test";
import assert from "node:assert/strict";

let writes = 0;
class Node {
  constructor(nodeType, nodeName) {
    Object.assign(this, { nodeType, nodeName, childNodes: [], parent: null });
  }
  get firstChild() { return this.childNodes[0] ?? null; }
  get nextSibling() { return this.parent?.childNodes[this.parent.childNodes.indexOf(this) + 1] ?? null; }
  contains(n) { return n === this || this.childNodes.some((c) => c.contains(n)); }
  remove() {
    writes++;
    if (document.activeElement && this.contains(document.activeElement)) document.activeElement = null;
    this.parent.childNodes.splice(this.parent.childNodes.indexOf(this), 1);
    this.parent = null;
  }
  insertBefore(n, at) {
    if (n.parent) n.remove();
    writes++;
    this.childNodes.splice(at ? this.childNodes.indexOf(at) : this.childNodes.length, 0, n);
    n.parent = this;
  }
}
class Text extends Node {
  constructor(text) { super(3, "#text"); this.text = text; }
  get nodeValue() { return this.text; }
  set nodeValue(v) { writes++; this.text = v; }
}
class Element extends Node {
  constructor(tag) { super(1, tag.toUpperCase()); this.attrs = new Map(); }
  get attributes() { return [...this.attrs].map(([name, value]) => ({ name, value })); }
  get id() { return this.attrs.get("id") ?? ""; }
  get content() { return this; }
  getAttribute(k) { return this.attrs.get(k) ?? null; }
  hasAttribute(k) { return this.attrs.has(k); }
  setAttribute(k, v) { writes++; this.attrs.set(k, v); }
  removeAttribute(k) { writes++; this.attrs.delete(k); }
  focus() { document.activeElement = this; }
  // Enough of a parser for the markup below: elements that close, with
  // quoted attributes, and text.
  set innerHTML(html) {
    this.childNodes = [];
    let at = this;
    const add = (n) => ((n.parent = at), at.childNodes.push(n), n);
    for (const [, close, tag, attrs, text] of html.matchAll(/<(\/)?(\w+)([^>]*)>|([^<]+)/g)) {
      if (text) add(new Text(text));
      else if (close) at = at.parent;
      else {
        at = add(new Element(tag));
        for (const [, k, v] of attrs.matchAll(/([\w-]+)(?:="([^"]*)")?/g)) at.attrs.set(k, v ?? "");
      }
    }
  }
}
const heard = {};
globalThis.window = globalThis;
globalThis.document = { activeElement: null, createElement: (tag) => new Element(tag) };
globalThis.addEventListener = (type, fn) => (heard[type] = fn);
mock.timers.enable({ apis: ["setTimeout"] });

const { write, patch, forget, unlessPressed } = await import("../src/reconcile.js");
const words = (n) => (n.nodeType === 3 ? n.text : n.childNodes.map(words).join(""));
const row = (id, tpm, state = "thinking") => `<li data-goto="${id}" class="${state}"><i class="sw"></i><span class="title">${id}</span><span class="tpm">${tpm}/m</span></li>`;
function count(fn) {
  writes = 0;
  fn();
  return writes;
}

test("the same HTML again writes nothing, and a number that changed writes only that", () => {
  const list = new Element("ol");
  write(list, row("a", 10) + row("b", 20));
  const [a, b] = list.childNodes;
  assert.equal(count(() => patch(list, row("a", 10) + row("b", 20))), 0);
  assert.equal(count(() => patch(list, row("a", 11) + row("b", 20))), 1);
  assert.deepEqual([list.childNodes[0] === a, list.childNodes[1] === b, words(a)], [true, true, "a11/m"]);
  patch(list, row("a", 11, "tool") + row("b", 20));
  assert.equal(a.getAttribute("class"), "tool");
});

test("rows that come, go and change places keep their own element, and the focus stays where it was", () => {
  const list = new Element("ol");
  write(list, row("a", 1) + row("b", 2) + row("c", 3));
  const [a, b, c] = list.childNodes;
  a.focus();
  patch(list, row("c", 3) + row("d", 4) + row("a", 1));
  assert.deepEqual(list.childNodes.map(words), ["c3/m", "d4/m", "a1/m"]);
  assert.ok(list.childNodes[0] === c && list.childNodes[2] === a && !list.contains(b));
  patch(list, row("a", 1) + row("c", 3));
  assert.equal(document.activeElement, a);
});

test("a box that comes above the others leaves them their own elements", () => {
  const el = new Element("div");
  write(el, `<div class="live-head"><button class="act">Go</button></div><div class="meter">1</div>`);
  const [head, meter] = el.childNodes;
  patch(el, `<div class="need-box">waiting</div><div class="live-head"><button class="act">Go</button></div><div class="meter">2</div>`);
  assert.ok(el.childNodes[1] === head && el.childNodes[2] === meter);
  assert.equal(words(el), "waitingGo2");
});

test("what something else draws is left alone, and what it changed is put right once it says so", () => {
  const el = new Element("div");
  const html = `<h2 class="title">Name</h2><div id="slot" data-keep></div>`;
  write(el, html);
  el.childNodes[1].innerHTML = "<p>theirs</p>";
  patch(el, html.replace("Name", "New"));
  assert.equal(words(el), "Newtheirs");
  // A rename's field in place of the title.
  el.childNodes[0].remove();
  patch(el, html.replace("Name", "New"));
  assert.equal(words(el), "theirs");
  forget(el);
  patch(el, html.replace("Name", "New"));
  assert.equal(words(el), "Newtheirs");
});

test("nothing is drawn where the pointer is pressed until it lets go, and once then", () => {
  const list = new Element("ol"), other = new Element("div");
  write(list, row("a", 1));
  let draws = 0, others = 0;
  const draw = () => draws++, drawOther = () => others++;
  heard.pointerdown({ target: list.childNodes[0].childNodes[1] });
  unlessPressed(list, draw);
  unlessPressed(list, draw);
  unlessPressed(other, drawOther);
  assert.deepEqual([draws, others], [0, 1]);
  heard.pointerup();
  assert.equal(draws, 0, "the click comes first");
  mock.timers.tick(0);
  assert.equal(draws, 1);
  unlessPressed(list, draw);
  assert.equal(draws, 2);
});
