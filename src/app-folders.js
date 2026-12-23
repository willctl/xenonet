// The folders each app is read from, from the console: its own, the ones you
// named beside it, and others XenoNet found that look like one, which nothing
// reads until you add them. Someone who keeps accounts apart gives each a
// folder of its own (CLAUDE_CONFIG_DIR, CODEX_HOME), and this is where the
// window reads them, as `xenonet folders` does. "App folders" in the palette
// and the identities window open it. Add and Remove are marked data-yours, as
// Connect is (electron/trust.js): XenoNet refuses both from a session.
import { escapeHtml as h, tildePath } from "./format.js";
import { call } from "./root.js";

const ROUTE = "/api/workspace/app-roots";
const named = (a) => a.roots.filter((r) => r.named).map((r) => r.root);

export function createAppFoldersPanel({ modals, sfx, toast, desktop = null, onConnect }) {
  let panel = null;
  let shown = null;
  // What the last change had to say, under the folders.
  let said = "";
  let busy = false;

  const get = () => call(ROUTE);

  // Each app's folders, each named one with whether something of XenoNet's is
  // still to add to its settings (null when that can't be read).
  async function read() {
    const [found, connect] = await Promise.all([get(), call("/api/engine/connect").catch(() => null)]);
    const left = (app, root) => {
      const e = connect?.roots?.find((r) => r.app === app && r.root === root)?.entry;
      return e ? e.broken.length > 0 || e.changes.some((c) => c.state !== "present" && !c.needs) : null;
    };
    return found.apps.map((a) => ({
      app: a.app,
      name: a.name,
      folders: a.roots.map((r) => ({ path: r.root ?? r.folder, named: r.named, toConnect: r.named ? left(a.app, r.root) : null })),
      candidates: a.candidates,
    }));
  }

  // Names the app's folders afresh: `edit` gives the new list from the one
  // saved now, not the one shown, so a folder named elsewhere since stays.
  async function change(app, edit) {
    const before = named((await get()).apps.find((a) => a.app === app));
    const after = await call(ROUTE, "PUT", { app, roots: edit(before) });
    return { added: named(after.apps.find((a) => a.app === app)).filter((r) => !before.includes(r)), hooks: after.hooks ?? [] };
  }

  const row = (app, path, what, buttons) => `<li data-af-path="${h(path)}" data-af-app="${h(app)}"><code title="${h(path)}">${h(tildePath(path))}</code><span class="dim">${what}</span><span class="af-do">${buttons}</span></li>`;

  function render() {
    panel.querySelector(".m-body").innerHTML = `
      <p class="pj-note">An app keeps its sessions and its sign-in in one folder. If you keep another account in a folder of its own (CLAUDE_CONFIG_DIR or CODEX_HOME), add it here, and XenoNet reads its sessions too. It reads no other folder until you add it.</p>
      ${shown
        .map(
          (a) => `
      <div class="d-k">${h(a.name)}</div>
      <ol class="d-list pj-rules af-list">
        ${a.folders.map((f) => (f.named ? row(a.app, f.path, f.toConnect ? "added by you · not connected" : "added by you", `${f.toConnect ? `<button class="act" data-af-connect title="See what XenoNet would add to this folder's settings">Connect…</button>` : ""}<button class="act" data-af-remove data-yours title="Stop reading it, and take XenoNet's hooks and MCP server out of it">Remove</button>`) : row(a.app, f.path, "its own, always read", ""))).join("")}
        ${a.candidates.map((c) => row(a.app, c, "looks like one, not read", `<button class="act" data-af-found data-yours>Add</button>`)).join("")}
      </ol>
      <div class="rt-pick af-pick" data-af-app="${h(a.app)}" data-yours-enter>
        <input class="rt-field" data-af-field aria-label="Another folder of ${h(a.name)}'s" placeholder="another folder: ~/.${h(a.app)}-work" spellcheck="false" autocomplete="off" />
        ${desktop?.chooseFolder ? `<button class="act" data-af-choose>Choose…</button>` : ""}
        <button class="act" data-af-add data-yours>Add</button>
      </div>`,
        )
        .join("")}
      <div class="rt-answer" data-af-said role="status">${said}</div>
      <div class="m-foot"><span class="grow"></span><span class="pj-foot">Kept by XenoNet on this computer</span></div>`;
  }

  // One change at a time: every control waits for it.
  async function act(work) {
    if (busy) return toast("XenoNet is still making the last change", true);
    const mine = panel;
    const controls = [...mine.querySelectorAll(".m-body button, .m-body input")];
    const saying = (html) => {
      said = html;
      const el = mine.querySelector("[data-af-said]");
      if (el) el.innerHTML = html;
    };
    busy = true;
    for (const c of controls) c.disabled = true;
    try {
      saying(`<div class="dim">One moment…</div>`);
      const done = await work();
      sfx("success");
      toast(done.toast);
      said = done.said ?? "";
      const next = await read();
      if (panel !== mine || !mine.isConnected) return;
      shown = next;
      render();
    } catch (err) {
      sfx("error");
      saying(`<div class="bad">✗ ${h(err.message)}</div>`);
      // Closed meanwhile, there's nowhere else to say it.
      if (!mine.isConnected) toast(err.message, true);
      for (const c of controls) c.disabled = false;
    } finally {
      busy = false;
    }
  }

  const add = (app, path) =>
    act(async () => {
      const { added } = await change(app, (roots) => [...roots, path]);
      return { toast: added.length ? `XenoNet reads ${tildePath(added[0])} now` : `XenoNet reads ${path} already` };
    });

  const remove = (app, path) =>
    act(async () => {
      const { hooks } = await change(app, (roots) => roots.filter((r) => r !== path));
      const kept = hooks.filter((x) => x.hooks !== "removed");
      return {
        toast: `XenoNet no longer reads ${tildePath(path)}`,
        said: kept.length
          ? kept.map((x) => `<div class="bad">! XenoNet couldn't take all of itself out of ${h(tildePath(x.root))}: ${h(x.why)}</div>`).join("")
          : hooks.map((x) => `<div class="rt-ok">✓ XenoNet's hooks and MCP server are out of ${h(tildePath(x.root))}.</div>`).join(""),
      };
    });

  async function choose(app, field) {
    const dir = await desktop.chooseFolder({ what: "app" }).catch(() => null);
    if (dir && field.isConnected) field.value = tildePath(dir);
  }

  async function open() {
    const mine = modals.open(
      `<header class="m-head"><div><div class="m-chip">▣ app folders</div><h2>Folders your apps are read from</h2><div class="m-sub">One for each account you keep apart</div></div><button class="act" data-mclose>Close ✕</button></header><div class="m-body"><div class="m-empty">Loading…</div></div>`,
      { cls: "rt", wide: true },
    );
    panel = mine;
    shown = null;
    said = "";
    const body = mine.querySelector(".m-body");
    const typed = (pick) => {
      const path = pick.querySelector("[data-af-field]").value.trim();
      if (path) add(pick.dataset.afApp, path);
    };
    body.addEventListener("click", (e) => {
      const b = e.target.closest("button");
      const at = b?.closest("[data-af-app]");
      if (!at) return;
      const { afApp: app, afPath: path } = at.dataset;
      if (b.matches("[data-af-found]")) add(app, path);
      else if (b.matches("[data-af-remove]")) remove(app, path);
      else if (b.matches("[data-af-connect]")) onConnect();
      else if (b.matches("[data-af-choose]")) choose(app, at.querySelector("[data-af-field]"));
      else if (b.matches("[data-af-add]")) typed(at);
    });
    body.addEventListener("keydown", (e) => {
      if (e.key === "Enter" && e.target.matches("[data-af-field]")) typed(e.target.closest("[data-af-app]"));
    });
    try {
      const next = await read();
      if (panel !== mine || !mine.isConnected) return;
      shown = next;
      render();
    } catch (err) {
      body.innerHTML = `<div class="m-empty">${h(err.message)}</div>`;
    }
  }

  // For the driver: the folders as the open panel shows them, what the last
  // change said, and where its buttons and fields are. Closed, only the
  // folders, read now.
  async function state() {
    if (!panel?.isConnected || !shown) return { open: false, apps: await read() };
    const centre = (el) => {
      const r = el?.getBoundingClientRect();
      return r?.width ? { x: Math.round(r.x + r.width / 2), y: Math.round(r.y + r.height / 2) } : null;
    };
    const rows = (sel) => Object.fromEntries([...panel.querySelectorAll(sel)].map((el) => [el.closest("[data-af-path]").dataset.afPath, centre(el)]));
    const picks = (sel) => Object.fromEntries([...panel.querySelectorAll(sel)].map((el) => [el.closest("[data-af-app]").dataset.afApp, centre(el)]));
    return {
      open: true,
      busy,
      apps: shown,
      said: panel.querySelector("[data-af-said]").textContent.trim(),
      at: { remove: rows("[data-af-remove]"), found: rows("[data-af-found]"), connect: rows("[data-af-connect]"), field: picks("[data-af-field]"), add: picks("[data-af-add]") },
    };
  }

  return { open, state };
}
