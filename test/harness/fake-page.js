// Just enough of a page for the panels' own logic (src/preview.js,
// src/palette.js, src/modals.js, src/replay.js), with no browser: an element
// finds a child by its selector, the same one each time until its HTML
// changes, and a click is told what it landed on. What the HTML says is read
// from the strings. Requests are answered by hand.
import { mock } from "node:test";

export function element() {
  let html = "";
  let kids = new Map();
  const heard = {};
  const classes = new Set();
  const el = {
    hidden: false, value: "", textContent: "", placeholder: "", disabled: false, dataset: {}, scrollTop: 0, scrollHeight: 0,
    style: { setProperty() {} },
    classList: { add: (c) => classes.add(c), remove: (c) => classes.delete(c), toggle: (c, on) => (on ? classes.add(c) : classes.delete(c)), contains: (c) => classes.has(c) },
    get innerHTML() { return html; },
    set innerHTML(v) { html = String(v); kids = new Map(); },
    querySelector(sel) { if (!kids.has(sel)) kids.set(sel, element()); return kids.get(sel); },
    querySelectorAll: () => [],
    addEventListener: (type, fn) => (heard[type] ??= []).push(fn),
    fire: (type, e = {}) => Promise.all((heard[type] ?? []).map((fn) => fn({ preventDefault() {}, stopPropagation() {}, stopImmediatePropagation() {}, target: el, ...e }))),
    // A click on what `sel` finds, with its data attributes.
    click: (sel, dataset = {}) => el.fire("click", { target: { closest: (s) => (s === sel ? { dataset } : null) } }),
    closest: () => null, setAttribute() {}, toggleAttribute() {}, contains: () => false, focus() {}, blur() {}, scrollIntoView() {}, append() {}, getContext: () => new Proxy({}, { get: () => () => ({ addColorStop() {} }) }), getBoundingClientRect: () => ({ left: 0, width: 1 }),
  };
  return el;
}

// The page's globals: elements by id, its window's keys, its frames run by
// `frames()`, and each request held until it's answered.
export function fakePage() {
  const ids = new Map();
  const byId = (id) => (ids.has(id) || ids.set(id, element()), ids.get(id));
  const page = element();
  let frames = new Map();
  let n = 0;
  const requests = [];
  Object.assign(globalThis, {
    devicePixelRatio: 1,
    document: { getElementById: byId, querySelector: () => element(), body: element(), createElement: element, documentElement: element(), addEventListener() {} },
    addEventListener: page.addEventListener,
    requestAnimationFrame: (fn) => (frames.set(++n, fn), n),
    cancelAnimationFrame: (id) => frames.delete(id),
    fetch: (url, init) => new Promise((resolve, reject) => {
      const settle = (fn) => async (v, status = 200) => { fn(v, status); for (let i = 0; i < 20; i++) await Promise.resolve(); };
      requests.push({ url, body: init?.body ? JSON.parse(init.body) : null, answer: settle((body, status) => resolve({ ok: status < 300, status, json: async () => body })), fail: settle(() => reject(new TypeError("fetch failed"))) });
    }),
  });
  mock.timers.enable({ apis: ["setTimeout"] });
  return {
    byId, page, requests,
    // The oldest unanswered request to a path that starts with `at`.
    take: (at) => { const r = requests.find((r) => r.url.startsWith(at)); if (r) requests.splice(requests.indexOf(r), 1); return r; },
    wait: (ms) => mock.timers.tick(ms),
    frames(t = 0) { const run = [...frames.values()]; frames = new Map(); run.forEach((fn) => fn(t)); return run.length; },
    waitingFrames: () => frames.size,
  };
}
