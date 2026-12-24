// What the keyboard and a screen reader need of a panel that opens over the
// page (src/modals.js, src/preview.js): its name, the focus while it's open,
// and the focus back where it was once it goes.

// The panels open now, the newest last.
const shown = [];

const CONTROLS = "a[href], button, input, select, textarea, summary, [tabindex]";
const controls = (panel) => [...panel.querySelectorAll(CONTROLS)].filter((el) => el.tabIndex >= 0 && !el.disabled && el.checkVisibility());

// Makes `panel`, already on the page, a dialog, and gives back what ends it:
// call that before it's hidden or replaced. `label` names one that has no
// title yet. The focus goes to the panel itself, never to a button in it, so
// an Enter or a Space meant for something else answers nothing. One that
// opens by itself while you type leaves you typing.
export function dialog(panel, { label } = {}) {
  const before = document.activeElement;
  panel.setAttribute("role", "dialog");
  panel.setAttribute("aria-modal", "true");
  panel.setAttribute("aria-label", label ?? panel.querySelector("h2")?.textContent ?? "");
  panel.tabIndex = -1;
  shown.push(panel);
  if (!before?.matches?.("input, textarea")) panel.focus({ preventScroll: true });
  return () => {
    shown.splice(shown.indexOf(panel), 1);
    const at = document.activeElement;
    // Something else has it, such as the terminal.
    if (at && at !== document.body && !panel.contains(at)) return;
    // What had it may be gone or hidden by now, and then nothing has.
    at?.blur();
    before?.focus?.({ preventScroll: true });
  };
}

// Tab goes round inside the panel the focus is in. A button that went as it
// was pressed leaves the focus nowhere: then it starts over in the newest.
function keepTab(e) {
  if (e.key !== "Tab" || e.defaultPrevented) return;
  const at = document.activeElement;
  const lost = !at || at === document.body;
  const panel = lost ? shown.at(-1) : shown.find((p) => p.contains(at));
  if (!panel) return;
  const all = controls(panel);
  const edge = e.shiftKey ? all[0] : all.at(-1);
  if (all.length && !lost && at !== edge && !(at === panel && e.shiftKey)) return;
  e.preventDefault();
  (e.shiftKey ? all.at(-1) : all[0])?.focus();
}
// The tests read the modules that use this without a page.
if (typeof window !== "undefined") addEventListener("keydown", keepTab);
