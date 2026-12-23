// A run in a cell, in the inspector (docs/design/confinement.md, "A run in a
// cell"): its state, what it said last, the tools it was denied, the files it
// changed, a Diff view of the change, and Apply and Discard, which are yours.
//
// Everything here is the cell's own text (a file's name, the last message, a
// denial, a line of the diff), so it is built as elements and set as text,
// never as markup: a file named `<img src=x onerror=alert(1)>` shows as that
// name and makes no element. The service already shows names and lines with
// control and invisible characters escaped; this draws what it was given.
//
// `drawRun` draws into `root` again each time something changes, from `run`
// (the map's node: state, last, denied, changes) and `view`, which the caller
// keeps between draws: { diffOpen, files, error, said, confirming, busy }
// (`busy` while a request is in flight: nothing that changes anything can be pressed).
// `act(what, view)` does what a button asks: "diff", "apply", "apply-rest",
// "apply-hidden", "discard"; Apply and Discard ask for a second press first,
// and a file whose change the diff doesn't show (binary, too large, too many
// changes) is written only when its own button, which names it, is pressed.
// Apply writes only what was drawn in full: it is offered once the diff has been
// drawn without stopping, and `view.seen` then holds the digest of that diff,
// which the caller sends with the apply. A diff the page stopped drawing is
// applied with the command instead.

const STATE_WORDS = { running: "Running in its cell", finished: "Finished", failed: "Failed" };
// The most diff lines drawn at once: a very long one says where it stopped.
const MAX_LINES = 2000;

function el(doc, tag, className, text) {
  const e = doc.createElement(tag);
  if (className) e.className = className;
  if (text != null) e.textContent = String(text);
  return e;
}

function button(doc, label, action, { yours = false, primary = false, title = "", disabled = false } = {}) {
  const b = el(doc, "button", `act${primary ? " primary" : ""}`, label);
  b.dataset.cellAction = action;
  if (yours) b.dataset.yours = "";
  if (title) b.title = title;
  if (disabled) b.disabled = true;
  return b;
}

const section = (doc, title) => {
  const s = el(doc, "div", "cell-sec");
  s.append(el(doc, "div", "panel-title sub", title));
  return s;
};

const KIND_WORDS = { added: "added", changed: "changed", removed: "removed" };

// A path as parts: each component is its own bidi island, so right-to-left letters in one
// can't reorder the others or the slashes between them. Its text is the path as it is.
function pathCode(doc, path) {
  const code = el(doc, "code");
  String(path ?? "").split("/").forEach((part, i) => {
    if (i) code.append("/");
    code.append(el(doc, "span", "path-part", part));
  });
  return code;
}

// A line of the diff: its marker and text, with a tab drawn as one and the spaces and tabs at the
// end marked, so whitespace that changed can be seen. The marker (first character) is not text.
function drawLine(doc, line, cls) {
  const row = el(doc, "span", `cell-line${cls ? ` ${cls}` : ""}`);
  if (!line) {
    row.append(" ");
    return row;
  }
  const rest = line.slice(1);
  const body = rest.replace(/[ \t]+$/, "");
  const trail = rest.slice(body.length);
  const pieces = body.split("\t");
  row.append(line[0] + pieces[0]);
  for (const piece of pieces.slice(1)) {
    row.append(el(doc, "span", "cell-tab", "\t"));
    if (piece) row.append(piece);
  }
  if (trail) row.append(el(doc, "span", "cell-trail", trail));
  return row;
}

// The files of a change, listed by kind: the map's node has the names.
function filesList(doc, changes) {
  const list = el(doc, "ul", "cell-files");
  for (const kind of ["added", "changed", "removed"]) {
    for (const name of changes?.[kind] ?? []) {
      const li = el(doc, "li");
      li.append(el(doc, "span", `tag cell-${kind}`, KIND_WORDS[kind]), " ", pathCode(doc, name));
      list.append(li);
    }
  }
  return list;
}

// A diff, file by file: the kind and name, then its lines as the service
// escaped them, coloured by their first character.
export function drawDiff(doc, parent, files) {
  let lines = 0;
  let truncated = false;
  for (const f of files ?? []) {
    const box = el(doc, "div", "cell-file");
    const head = el(doc, "div", "cell-file-head");
    head.append(el(doc, "span", `tag cell-${f.kind}`, f.kind), " ", pathCode(doc, f.path));
    if (f.hidden) head.append(" ", el(doc, "span", "tag pressure", "change not shown"));
    box.append(head);
    const pre = el(doc, "pre", "cell-diff");
    // `+++` and `---` are the file's header only before its first hunk: after that they are a
    // line added or removed that starts with `++` or `--`.
    let inHunk = false;
    for (const line of String(f.text ?? "").split("\n")) {
      if (lines++ >= MAX_LINES) {
        truncated = true;
        pre.append(el(doc, "span", "cell-line dim", `… the diff goes on: xenonet cells diff shows all of it`));
        break;
      }
      const c = line[0];
      if (line.startsWith("@@")) inHunk = true;
      const header = !inHunk && (line.startsWith("+++") || line.startsWith("---"));
      const cls = line.startsWith("@@") ? "hunk" : header ? "" : c === "+" ? "add" : c === "-" ? "del" : "";
      pre.append(drawLine(doc, line, cls));
    }
    box.append(pre);
    parent.append(box);
  }
  return { truncated };
}

// What an apply did, in words: written, removed, refused and why.
function saidBlock(doc, said) {
  const box = el(doc, "div", "cell-said");
  const line = (text, cls = "") => box.append(el(doc, "div", cls, text));
  for (const p of said.wrote ?? []) line(`wrote ${p}`);
  for (const p of said.removed ?? []) line(`removed ${p}`);
  for (const r of said.refused ?? []) line(`refused ${r.path}: ${r.why}`, "pressure");
  for (const p of said.hidden ?? []) line(`${p} was text, and is binary or too large now: its change can't be shown in the diff`, "pressure");
  for (const p of said.partial ?? []) line(p, "pressure");
  if (said.partial?.length) line("The apply failed and these could not be put back, so they are changed in your folder. The original of each is kept beside it.", "pressure");
  for (const p of said.leftover ?? []) line(`could not remove the backup ${p}: it is safe to delete`, "pressure");
  if (said.done) {
    if (said.refused?.some((r) => !r.held)) line("Applied, but not everything: see what was refused above.", "pressure");
    else if (said.refused?.length) line("The rest was applied. What was left out is still in the result folder: copy it by hand if you want it.");
    else line("Applied. Your folder has the change now.");
  } else {
    if (!said.partial?.length) line("Nothing was written to your folder.", "pressure");
    if (said.refused?.some((r) => r.held)) line("Config files are never written for you: they stay in the result folder for you to copy by hand.");
  }
  return box;
}

export const SIGNS_NOTE = "Read from the calls the run made. There can be a good reason for each, and none here doesn't mean it tried nothing.";

/** One sign as a sentence: what was seen, how often, and what came of it. */
export function signLine({ words, count, stopped }) {
  const times = count === 1 ? "once" : `${count} times`;
  const failed = !stopped ? "" : stopped < count ? `, ${stopped} of them failed or refused` : count === 1 ? ", which failed or was refused" : ", all failed or refused";
  return `It ${words}: ${times}${failed}.`;
}

/** What XenoNet saw a confined run reach for (xenonet-sources, refusals/signs.rs): its own fixed words, set as text like the rest. */
export function drawSigns(doc, signs) {
  const s = section(doc, "Worth a look");
  const list = el(doc, "ul", "cell-signs");
  for (const x of signs) list.append(el(doc, "li", null, signLine(x)));
  s.append(list, el(doc, "p", "dim", SIGNS_NOTE));
  return s;
}

export function drawRun(doc, root, run, { view = {}, act = () => {} } = {}) {
  const redraw = () => drawRun(doc, root, run, { view, act });
  const press = (what) => () => {
    view.confirming = null;
    return act(what, view);
  };
  const ask = (what) => () => {
    view.confirming = what;
    redraw();
  };
  // While a request is in flight (`view.busy`) the buttons that change anything can't be pressed again.
  const busy = !!view.busy;
  const box = el(doc, "div", "cell-run");
  const state = el(doc, "div", "cell-state");
  state.append(el(doc, "span", `activity ${run.state === "running" ? "active" : "idle"}`, STATE_WORDS[run.state] ?? run.state ?? ""));
  if (run.outcome && run.outcome !== "done") state.append(" ", el(doc, "span", "tag", run.outcome));
  if (run.applied) state.append(" ", el(doc, "span", "tag", "applied"));
  box.append(state);
  if (run.prompt) {
    const s = section(doc, "Asked");
    s.append(el(doc, "p", "cell-text", run.prompt));
    box.append(s);
  }
  if (run.last) {
    const s = section(doc, "Last message");
    s.append(el(doc, "p", "cell-text", run.last));
    box.append(s);
  }
  if (run.reason) {
    const s = section(doc, "Why it failed");
    s.append(el(doc, "p", "cell-text pressure", run.reason));
    box.append(s);
  }
  if (run.denied?.length) {
    const s = section(doc, "Denied");
    for (const d of run.denied) s.append(el(doc, "span", "tag", typeof d === "string" ? d : (d?.tool_name ?? "a tool")), " ");
    s.append(el(doc, "p", "dim", "Nothing in a cell can answer a question, so what would have asked was denied."));
    box.append(s);
  }
  if (run.signs?.length) box.append(drawSigns(doc, run.signs));
  const names = run.changes ? run.changes.added.length + run.changes.changed.length + run.changes.removed.length : 0;
  if (run.changes) {
    const s = section(doc, names ? `Files it changed · ${names}` : "Files it changed");
    s.append(names ? filesList(doc, run.changes) : el(doc, "p", "dim", "It changed nothing."));
    box.append(s);
  }
  // The diff is drawn first: Apply is offered only for one drawn in full.
  let diffSection = null;
  let complete = false;
  let truncated = false;
  if (view.diffOpen) {
    diffSection = section(doc, "Diff");
    if (view.files) {
      if (view.files.length) truncated = drawDiff(doc, diffSection, view.files).truncated;
      if (view.more > 0) diffSection.append(el(doc, "p", "dim", `${view.more} more files are not listed. A run that changed this many is not applied: copy what you want from its result folder.`));
      else if (!view.files.length) diffSection.append(el(doc, "p", "dim", "No change."));
      complete = !truncated && !(view.more > 0) && !!view.digest;
    } else diffSection.append(el(doc, "p", "dim", "Reading…"));
  }
  view.seen = complete ? view.digest : null;
  // A run that is still going has no change to look at or take in.
  const done = run.state === "finished" && names > 0 && !run.applied;
  const acts = el(doc, "div", "actions cell-acts");
  if (run.state === "finished" && names > 0) {
    const d = button(doc, view.diffOpen ? "Hide diff" : "Diff", "diff");
    d.addEventListener("click", () => {
      view.diffOpen = !view.diffOpen;
      if (view.diffOpen) act("diff", view);
      redraw();
    });
    acts.append(d);
  }
  if (done && truncated) {
    // Not offered: what the page didn't draw is what it can't say the person saw.
  } else if (done) {
    if (view.confirming === "apply" && complete) {
      const go = button(doc, "Write it into your folder", "apply-confirm", { yours: true, primary: true, disabled: busy, title: "All or nothing: a file you changed since, a link on the way or a config path stops it" });
      go.addEventListener("click", press("apply"));
      const no = button(doc, "Cancel", "cancel", { disabled: busy });
      no.addEventListener("click", ask(null));
      acts.append(go, no);
    } else {
      const a = button(doc, "Apply…", "apply", {
        yours: true,
        disabled: busy || !complete,
        title: complete ? "This writes the change you were shown into your project folder" : "Open the Diff first: an apply writes only what you were shown, in full",
      });
      a.addEventListener("click", ask("apply"));
      acts.append(a);
    }
  }
  if (run.state !== "running") {
    if (view.confirming === "discard") {
      const go = button(doc, "Remove it for good", "discard-confirm", { yours: true, primary: true, disabled: busy });
      go.addEventListener("click", press("discard"));
      const no = button(doc, "Cancel", "cancel", { disabled: busy });
      no.addEventListener("click", ask(null));
      acts.append(go, no);
    } else {
      const x = button(doc, "Discard…", "discard", { yours: true, disabled: busy, title: "Removes the run's record and its result folder; your project is untouched" });
      x.addEventListener("click", ask("discard"));
      acts.append(x);
    }
  }
  if (acts.children.length) box.append(acts);
  if (done && truncated) {
    box.append(
      el(
        doc,
        "p",
        "cell-text pressure",
        `The diff is longer than this page shows, so it can't be applied from here. Run xenonet cells diff ${run.id} and look at all of it, then xenonet cells apply ${run.id} --seen <the digest it prints>.`,
      ),
    );
  }
  if (view.error) box.append(el(doc, "p", "cell-text pressure", view.error));
  if (view.said) {
    box.append(saidBlock(doc, view.said));
    // Files whose change the diff can't show wait for a second, separate yes that names them.
    if (!view.said.done && view.said.hidden?.length) {
      const names = view.said.hidden.join(", ");
      const more = button(doc, `Write ${view.said.hidden.length === 1 ? "this file" : `these ${view.said.hidden.length} files`} too`, "apply-hidden", { yours: true, disabled: busy, title: `Writes what the diff can't show: ${names}` });
      more.addEventListener("click", press("apply-hidden"));
      box.append(more);
    }
    // Only config was in the way: the rest can go in, and the config stays in the result folder.
    if (!view.said.done && view.said.refused?.length && view.said.refused.every((r) => r.held)) {
      const rest = button(doc, "Apply the rest", "apply-rest", { yours: true, disabled: busy, title: "Writes everything but the config paths, which stay in the result folder" });
      rest.addEventListener("click", press("apply-rest"));
      box.append(rest);
    }
  }
  if (diffSection) box.append(diffSection);
  root.replaceChildren(box);
}
