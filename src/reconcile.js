// Draws a panel's HTML again without taking away what you're doing in it.
// Live events redraw the panels as often as twice a second: replacing their
// elements each time would lose a click whose press and release fall on
// either side of a redraw, the focus, and any text you've selected.

// The HTML each element was last given.
const drawn = new WeakMap();

// Gives an element new contents, for something else than it showed.
export function write(el, html) {
  el.innerHTML = html;
  drawn.set(el, html);
}

// Something other than write or patch changed what's in it, so the next
// patch looks at what's there even when the HTML is the same.
export const forget = (el) => drawn.delete(el);

// Changes only what differs from what an element shows. An element marked
// data-keep is left with what's in it, which something else draws.
export function patch(el, html) {
  if (drawn.get(el) === html) return;
  const next = document.createElement("template");
  next.innerHTML = html;
  const focused = document.activeElement;
  patchChildren(el, next.content);
  drawn.set(el, html);
  // An element that moved lost its focus.
  if (focused && focused !== document.activeElement && el.contains(focused)) focused.focus({ preventScroll: true });
}

// What tells one child from its siblings: what it's about, else its first
// class. Children with the same key are matched in order.
function keyOf(n) {
  if (n.nodeType !== 1) return n.nodeName;
  const own = n.id || n.getAttribute("data-goto") || n.getAttribute("data-action") || n.getAttribute("class")?.trim().split(/\s+/)[0];
  return `${n.nodeName} ${own ?? ""}`;
}

function patchChildren(from, to) {
  const old = new Map();
  for (const n of from.childNodes) {
    const key = keyOf(n);
    if (!old.has(key)) old.set(key, []);
    old.get(key).push(n);
  }
  const next = [...to.childNodes].map((n) => {
    const was = old.get(keyOf(n))?.shift();
    if (!was) return n;
    patchNode(was, n);
    return was;
  });
  for (const gone of old.values()) for (const n of gone) n.remove();
  let at = from.firstChild;
  for (const n of next) {
    if (n === at) at = at.nextSibling;
    else from.insertBefore(n, at);
  }
}

function patchNode(from, to) {
  if (from.nodeType !== 1) {
    if (from.nodeValue !== to.nodeValue) from.nodeValue = to.nodeValue;
    return;
  }
  for (const { name, value } of to.attributes) if (from.getAttribute(name) !== value) from.setAttribute(name, value);
  for (const { name } of [...from.attributes]) if (!to.hasAttribute(name)) from.removeAttribute(name);
  if (!to.hasAttribute("data-keep")) patchChildren(from, to);
}

// Where the pointer is pressed, until it lets go, and what waits for that.
let pressed = null;
const waiting = new Set();

// Draws now, or once the pointer is let go if it's pressed in `box`: a row
// that moved or went from under it would take the click with it.
export function unlessPressed(box, draw) {
  if (pressed && box.contains(pressed)) waiting.add(draw);
  else draw();
}
function letGo() {
  pressed = null;
  const draws = [...waiting];
  waiting.clear();
  for (const draw of draws) draw();
}
// The tests read the modules that use this without a page.
if (typeof window !== "undefined") {
  addEventListener("pointerdown", (e) => (pressed = e.target), true);
  // After the click, which comes right after the release. A menu, or
  // another window, can take the release for itself.
  for (const type of ["pointerup", "pointercancel", "contextmenu", "blur"]) addEventListener(type, () => setTimeout(letGo), true);
}
