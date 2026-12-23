// Connect your agents (Claude Code, Codex, and Grok Build when it's here):
// what XenoNet would add to their settings so that every session, in every
// project, can see the others and message them through XenoNet's engine
// (crates/xenonet-engine/src/connect.rs does the adding). It shows each change before anything happens, then adds it all,
// or takes it all out again. Connect is marked data-yours, as Allow and New
// token are (docs/design/actors/interface.md, section 5): yours alone.
import { escapeHtml as h } from "./format.js";

const STATE = { present: ["✓", "added"], missing: ["+", "to add"], different: ["↻", "to update"], remove: ["−", "to take out"] };

export function createConnectPanel({ modals, toast, sfx }) {
  let panel = null;
  // The apps the panel shows: those that are here, as each says.
  let shown = [];

  function render(d) {
    shown = d.apps.filter((a) => a.installed !== false);
    // Each app, then the folders you named for it, whose names say which.
    const parts = shown.flatMap((a) => [a, ...(d.roots ?? []).filter((r) => r.app === a.app).map((r) => r.entry)]);
    const changes = parts.flatMap((a) => a.changes);
    // One that needs a command that isn't here can't be made.
    const done = shown.length > 0 && changes.every((c) => c.state === "present" || c.needs) && parts.every((a) => !a.broken.length);
    // What XenoNet's plugin for Claude Code carries isn't connect's to take out.
    const any = changes.some((c) => c.state !== "missing" && c.via !== "plugin");
    const app = (a) => `
      <div class="d-k">${h(a.name)}${a.cli ? "" : ` <span class="dim">· command not found</span>`}</div>
      <ol class="d-list cx-list">${a.changes
        .map((c) => {
          const [glyph, label] = c.needs ? ["·", `needs the ${c.needs} command`] : (STATE[c.state] ?? ["?", c.state]);
          return `<li class="cx-${c.state}"><span class="cx-state" title="${label}">${glyph}</span><span class="cx-what">${h(c.what)}<span class="dim">${h(c.where)}</span><code>${h(c.detail)}</code></span></li>`;
        })
        .join("")}</ol>
      ${[...a.broken, ...a.notes].map((n) => `<p class="cx-note">${h(n)}</p>`).join("")}`;
    panel.querySelector(".m-body").innerHTML = `
      <p class="cx-intro">Once connected, each session can see which others work in its repo and on what. It gets a warning before it edits a file another session is working on, and it can message the others. XenoNet adds only these entries, and keeps a copy of each settings file the first time it changes one. Sessions already running pick it up when they restart.</p>
      ${shown.length ? parts.map(app).join("") : `<p class="cx-note">Connect works with ${h(new Intl.ListFormat("en-GB").format(d.apps.map((a) => a.name)))}, and none of them is on this computer yet. Install one, then open this again.</p>`}
      ${d.demo ? `<p class="cx-note">This is the demo, with made-up sessions. Connect your agents from XenoNet instead.</p>` : ""}
      <div class="m-foot">
        <button class="act primary" data-cx-apply data-yours ${done || !shown.length || d.demo ? "disabled" : ""}>${done ? "Connected" : any ? "Update" : "Connect"}</button>
        ${any ? `<button class="act" data-cx-remove>Disconnect</button>` : ""}
        <span class="grow"></span><span class="dim">Through XenoNet on port ${d.port}</span>
      </div>`;
  }

  async function run(method, body) {
    const res = await fetch("/api/engine/connect", { method, headers: { "content-type": "application/json" }, body: body ? JSON.stringify(body) : undefined });
    const data = await res.json();
    if (!res.ok) throw new Error(data.error ?? res.statusText);
    return data;
  }

  async function open() {
    panel = modals.open(
      `<header class="m-head"><div><div class="m-chip">⬡ connect</div><h2>Connect your agents</h2><div class="m-sub">Their sessions reach each other through XenoNet</div></div><button class="act" data-mclose>Close ✕</button></header><div class="m-body"><div class="m-empty">Checking your agents' settings…</div></div>`,
      { wide: true, cls: "cx" },
    );
    panel.addEventListener("click", async (e) => {
      const apply = e.target.closest("[data-cx-apply]"), remove = e.target.closest("[data-cx-remove]");
      if (!apply && !remove) return;
      e.target.disabled = true;
      try {
        render(await run(apply ? "POST" : "DELETE", apply ? { apps: shown.map((a) => a.app) } : null));
        sfx("success");
        toast(apply ? "Connected. Restart running sessions to pick it up." : "Disconnected");
      } catch (err) {
        sfx("error");
        toast(`Couldn't change the settings: ${err.message}`, true);
        e.target.disabled = false;
      }
    });
    try {
      render(await run("GET"));
    } catch (err) {
      panel.querySelector(".m-body").innerHTML = `<div class="m-empty">${h(err.message)}</div>`;
    }
  }

  return { open };
}
