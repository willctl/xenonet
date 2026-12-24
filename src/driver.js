// Drives XenoNet by meaning rather than by pixel, for scripts, tests and
// agents. This is the page's half of the control channel: the desktop app's
// main process calls it (electron/control.js) on behalf of
// test/harness/control.js, the console MCP server (crates/xenonet-mcp/src/console.rs) and
// the end-to-end tests. Available in installed Desktop and development builds.
//
// Actions wait for the view to settle (the layout cooled, camera moves and
// any gathering at rest) and return the state that follows, so a caller never
// sleeps for a fixed time. Everything returned is plain JSON.

import { themeState, THEME } from "./theme.js";
import { isActorId } from "./actors.js";
import { formOf } from "./actors-model.js";
import { tokenWords } from "./actor-requests.js";
import { environmentState } from "./environment.js";
import { hereId } from "./hosts.js";
import { remoteBrief } from "./network-model.js";

export const VERSION = 1;

// A frame, or a tenth of a second if frames have stopped (a hidden tab).
// What a session a guest network reached is called to an agent driving the
// window: the window shows its real title, the console's tools don't.
const GUEST_TITLE = "a session a guest network reached";
const frame = () => new Promise((resolve) => (requestAnimationFrame(() => resolve()), setTimeout(resolve, 100)));

// Until the modal panel's opening transition is done: its controls are where
// they'll stay then.
const panelStill = async () => {
  await new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r)));
  const el = document.querySelector("#modal .m-panel");
  await Promise.all((el?.getAnimations({ subtree: true }) ?? []).map((a) => a.finished.catch(() => {})));
};

// An on-or-off argument, which a script step passes as text.
const yes = (v) => v !== false && !["false", "off", "no", "0"].includes(String(v).toLowerCase());

const PLACES = new Set(["project", "native", "zone"]);

// The panels a column shows, by their sheet's id (the inspector's is
// "selected"): those laid out now, not hidden.
const shownPanels = (column) => [...document.querySelectorAll(`${column} > .panel[data-sheet]`)].filter((p) => !p.hidden && getComputedStyle(p).display !== "none").map((p) => p.dataset.sheet);

// What's still moving: the scene (layout, camera, gathering, a change of
// theme; see motion in scene.js) and CSS transitions in flight, such as a
// panel opening or closing. Decorative CSS animations don't count, nor do
// live readouts gliding to each new reading (data-live), such as this
// computer's load: they never stop.
function motion(scene) {
  const m = scene.motion();
  const transitions = document.getAnimations().filter((a) => a instanceof CSSTransition && a.playState === "running" && !a.effect?.target?.closest?.("[data-live]")).length;
  // A change of theme counts from when it's asked for (see themeState).
  const theme = m.theme || themeState().pending;
  return { ...m, theme, transitions, settled: m.settled && !transitions && !theme };
}

export function createDriver(app) {
  const { scene, alerts, palette, modals, preview, replay } = app;

  const nodeOf = (id) => (isActorId(id) ? scene.actor(id) : null) ?? scene.getNode(id) ?? app.graph()?.nodes.find((n) => n.id === id) ?? null;
  const liveOf = (id) => app.live()?.sessions.find((s) => s.id === id) ?? null;

  // An actor (actors.js) as the layer draws it: who, whether it's there,
  // what it's doing and how XenoNet knows, its form and color in the theme,
  // and the nodes it beams into now.
  function actorBrief(rec) {
    const s = rec.snapshot;
    return { id: rec.id, kind: "actor", title: s.kind === "human" ? "You" : s.name, drawn: true, actorKind: s.kind, presence: s.presence, status: s.status ?? null, via: s.via ?? [], product: s.product?.id ?? null, form: formOf(s, THEME), color: `#${rec.color.getHexString()}`, beams: scene.actorLayer.targetsOf(rec.id) };
  }

  const markedId = (id) => !!app.graph()?.nodes.find((x) => x.id === id)?.marked;
  function brief(n) {
    if (!n) return null;
    n = n.marked || !markedId(n.id) ? n : { ...n, marked: true };
    if (n.kind === "actor") return actorBrief(n);
    const out = { id: n.id, kind: n.kind, title: n.marked ? GUEST_TITLE : (n.title ?? n.name ?? n.id), drawn: !!scene.getNode(n.id) };
    if (n.marked) out.marked = true;
    if (n.kind === "session") {
      const home = nodeOf(scene.homeOf(n.id) ?? "");
      const live = liveOf(n.id);
      Object.assign(out, { app: n.app, project: home ? (home.marked ? GUEST_TITLE : (home.name ?? home.title)) : null, activity: n.activity, status: live?.status ?? "idle" });
      if (n.archived) out.archived = true;
      // A run in a cell: where it ran, and how it stands.
      if (n.runsIn === "cell") Object.assign(out, { runsIn: "cell", cell: { state: n.cell?.state ?? null, applied: !!n.cell?.applied } });
      // What XenoNet saw a confined run reach for, by its codes.
      const signs = n.cell?.signs ?? n.signs;
      if (signs?.length) out.signs = signs.map((x) => x.code);
      if (live?.needsYou) out.needsYou = live.needsYou.kind;
      if (n.ranAs && app.identities) out.ranAs = app.identities.label(n.ranAs.id);
      if (live?.stuck) out.stuck = live.stuck.reasons;
    } else if (PLACES.has(n.kind)) {
      out.active = !!n.active;
      if (n.repo?.dirty) out.uncommitted = n.repo.dirty;
      // This machine's checkout of a project: the project it's in, or for a
      // candidate the one it would join once you confirm it.
      if (n.checkout && !n.host) out.checkout = { id: n.checkout, project: n.projectId ?? null, confirmed: n.confirmed !== false };
    } else if (n.kind === "host") out.state = n.state;
    // From another machine (hosts.js): which, and whether it's live; one in
    // your network says so, and for a session whether it waits on you.
    if (n.host) Object.assign(out, { host: n.host, ...(n.stale ? { stale: true } : {}), ...(n.network ? { network: n.network } : {}), ...(n.presence ? { waits: !!n.presence.waits } : {}) });
    // In network mode, this machine's are labelled too, for showing only:
    // they have no host, which is what marks another machine's.
    else if (n.kind !== "core" && n.kind !== "host" && hereId()) out.machine = { id: hereId(), here: true };
    return out;
  }

  // A candidate checkout's Confirm button in the inspector, where it is:
  // yours alone to press (data-yours).
  function withConfirm(b) {
    if (!b?.checkout || b.checkout.confirmed) return b;
    const r = document.querySelector("[data-confirm-checkout]")?.getBoundingClientRect();
    b.checkout.at = { confirm: r?.width ? { x: Math.round(r.x + r.width / 2), y: Math.round(r.y + r.height / 2) } : null };
    return b;
  }

  function alertBrief(it) {
    if (it.kind === "review") return { kind: "review", sessions: it.ids };
    if (it.kind === "collision") return { kind: "collision", sessions: [it.a, it.b], files: it.files };
    // A program asking to be an actor (actorRequests has the rest), or how
    // many ask, in a window without the key; an actor waiting on you.
    if (it.kind === "request") return { kind: "request", request: it.id, actor: it.request.actor, name: it.request.name, ...(it.request.gateway ? { gatewayToken: true } : {}) };
    if (it.kind === "requests") return { kind: "requests", count: it.count };
    // What waits on you says whether it sounds here: only where you are,
    // in a network.
    if (it.kind === "actor-need") return { kind: "actor-need", actor: it.id, waits: it.sub, text: it.text, chime: it.chime !== false };
    // Another machine's agent waiting on you or stuck, in a network: which
    // machine, and for a wait whether it sounds here.
    if (it.kind === "remote-need" || it.kind === "remote-stuck") return remoteBrief(it, markedId);
    if (it.kind === "need") return { kind: "need", session: it.id, text: it.text, chime: it.chime !== false };
    return { kind: it.kind, session: it.id, text: it.text };
  }

  function state() {
    const graph = app.graph();
    const live = app.live();
    const selected = app.selectedId();
    const count = (kinds) => graph?.nodes.filter((n) => kinds.includes(n.kind)).length ?? 0;
    return {
      version: VERSION,
      selection: selected ? withConfirm(brief(nodeOf(selected))) : null,
      gathered: scene.gathering(),
      identities: { filter: app.identities?.selected ?? [], masked: !!app.identities?.masked },
      // The toggles under Filters: each app's sessions, archived ones, and
      // the folders outside the projects folder.
      filters: app.hud?.filters ? { ...app.hud.filters } : null,
      overlays: { palette: palette.isOpen, modal: modals.isOpen, needsYou: !!app.needsYou?.isOpen, network: !!app.network?.isOpen, preview: preview.isOpen, rename: !!app.hud?.renaming, terminal: !!app.terminal()?.isOpen, wallpaper: app.wallpaper(), replay: replay.active, film: app.film && app.film.state !== "idle" ? app.film.state : false, export: !!app.exportPanel?.isOpen, switcher: !!app.themes?.switcher.isOpen, gallery: !!app.themes?.gallery.isOpen },
      alerts: alerts.items.map(alertBrief),
      counts: {
        nodes: graph?.nodes.length ?? 0,
        drawn: scene.nodes().length,
        projects: count(["project", "native", "zone"]),
        sessions: count(["session"]),
        // Sessions by app, on the map and drawn now, through the filters.
        apps: Object.fromEntries(["claude", "codex", "grok"].map((a) => [a, { sessions: graph?.nodes.filter((n) => n.kind === "session" && n.app === a).length ?? 0, drawn: scene.nodes().filter((n) => n.kind === "session" && n.app === a && scene.shown(n.id)).length }])),
        working: live?.sessions.filter((s) => s.status !== "idle").length ?? 0,
        actors: scene.actors().length,
        beams: scene.actorLayer.beams().length,
        requests: app.actorRequests?.view().waiting ?? 0,
        // Everything waiting on you, as the Needs you panel counts it.
        needsYou: app.needsYou?.state().count ?? 0,
      },
      motion: motion(scene),
      still: scene.still,
      // How often the map draws now (render-budget.js): the pace, what it
      // sees (seen, focused, driven, recording, lively), the frame rate
      // it keeps (null for every frame the display offers) and the frames
      // drawn so far.
      render: renderState(),
      // How the console draws its panels: plainPanels, solid without the
      // glass blur behind them (the palette's plain panels).
      look: app.look?.get() ?? null,
      view: scene.view(),
      viewport: { width: innerWidth, height: innerHeight, dpr: devicePixelRatio },
      // The narrow screen's sheet of panels: which is open, if the screen is narrow.
      sheet: app.sheet?.() ?? null,
      // The panels each column shows now, by their sheet's id: on a wide
      // screen, the right column is the inspector alone while something is
      // selected.
      panels: { left: shownPanels(".hud-left"), right: shownPanels(".hud-right") },
      // The theme drawn, the one in use (they differ while previewing), and
      // how many changes of theme have been drawn.
      theme: themeState(),
      environment: app.environments?.state() ?? environmentState(),
      mcp: app.hud?.mcp?.state() ?? null,
      // The switcher's list and the theme highlighted in it, and the
      // gallery's cards, the one looked at and a theme just made; null
      // while closed.
      themes: { switcher: app.themes?.switcher.state() ?? null, gallery: app.themes?.gallery.state() ?? null },
      errors: app.errors.length,
      // Other machines on the map and how each stands (hosts.js).
      hosts: (graph?.hosts ?? []).map((x) => ({ id: x.id, state: x.state })),
    };
  }

  function renderState() {
    const d = scene.drawingState();
    return { ...d, fps: Number.isFinite(d.fps) ? d.fps : null };
  }

  // Resolves once the map has drawn its next frame, or after `ms` if none
  // comes. What's under the pointer is worked out as a frame is drawn, and
  // a map drawn in software (as on a machine with no GPU) can be a second
  // between frames, longer than frame() waits.
  const waiting = new Set();
  scene.onDrawn(() => {
    for (const done of waiting) done();
    waiting.clear();
  });
  const drawn = (ms = 5000) =>
    new Promise((resolve) => {
      const done = () => (clearTimeout(timer), resolve());
      const timer = setTimeout(() => (waiting.delete(done), resolve()), ms);
      waiting.add(done);
    });

  // Resolves once the view has stayed settled for a few frames, and the
  // map has drawn it (at rest it draws only so often; see render-budget.js).
  async function settled({ timeout = 15000 } = {}) {
    const t0 = performance.now();
    for (let calm = 0; ; ) {
      await frame();
      const m = motion(scene);
      calm = m.settled ? calm + 1 : 0;
      if (calm >= 3) {
        scene.wake();
        await drawn();
        // Still settled once drawn; something that moved meanwhile is
        // waited out too.
        if (motion(scene).settled) return { waitedMs: Math.round(performance.now() - t0) };
        calm = 0;
      }
      if (performance.now() - t0 > timeout) {
        const m = motion(scene);
        const what = [m.layout && "the layout", m.camera && "the camera", m.moves && `${m.moves} gathering nodes`, m.theme && "a change of theme", m.transitions && `${m.transitions} CSS transitions`].filter(Boolean).join(", ");
        throw new Error(`still moving after ${timeout} ms: ${what}`);
      }
    }
  }

  // Runs an action, waits for the view to settle unless asked not to, and
  // returns the state that follows.
  async function act(run, { settle = true, timeout } = {}) {
    await run();
    if (settle) await settled({ timeout });
    else await frame();
    return state();
  }

  function known(id) {
    if (id != null && !nodeOf(id)) throw new Error(`XenoNet has no node "${id}"; find lists the ids`);
    return id;
  }

  return {
    version: VERSION,
    async terminal(action = "list", options = {}) {
      const terminal = app.terminal();
      if (!terminal) throw new Error("Terminals need XenoNet Desktop.");
      if (action === "open") await terminal.show({ ...options, fresh: true });
      else if (action === "read") return { text: terminal.bufferText(options.lines ?? 100), tabs: terminal.debug };
      else if (action === "write") terminal.write(options.id, options.text);
      else if (action === "close") terminal.close(options.id);
      else if (action !== "list") throw new Error("Use list, open, read, write or close.");
      return { tabs: terminal.debug };
    },
    state,
    settled,
    // Resolves once the map has drawn its next frame, with the frames drawn
    // so far. Given a point `at` with no map under it (a panel, say), it
    // doesn't wait.
    async drawn({ timeout = 5000, at = null } = {}) {
      const onMap = !at || !!document.elementFromPoint(at.x, at.y)?.closest("#scene");
      if (onMap) {
        scene.wake();
        await drawn(timeout);
      }
      return { frames: scene.drawingState().frames, waited: onMap };
    },

    // Nodes whose id, title or name contain every word of `query`, drawn
    // ones first, then the most recent. `kind` narrows it: session, project,
    // native (a Codex project), zone (a folder outside the projects folder),
    // resource (a shared system), wiki (the shared context), page (a context
    // page), core, host (another machine's XenoNet, in your network) or
    // actor (actors beside the map, by id, name and
    // product, after the nodes when not narrowed, so words that found a node
    // still find it first). A node from another machine says which host
    // it's on: a session there by its agent's agt_, its projects and host
    // node by ids that start with @<host>:.
    find({ query = "", kind = null, limit = 20 } = {}) {
      const words = String(query).toLowerCase().split(/\s+/).filter(Boolean);
      const when = (n) => n.updatedAt ?? n.lastActivity ?? n.snapshot?.lastSeen ?? 0;
      const actors = !kind || kind === "actor" ? scene.actors().filter((a) => words.every((w) => `${a.id} ${a.snapshot.kind === "human" ? "you" : a.snapshot.name} ${a.snapshot.product?.id ?? ""}`.toLowerCase().includes(w))) : [];
      const all = kind === "actor" ? [] : (app.graph()?.nodes ?? []).filter((n) => {
        if (kind && n.kind !== kind) return false;
        const hay = `${n.id} ${n.marked || markedId(n.id) ? "" : `${n.title ?? ""} ${n.name ?? ""}`}`.toLowerCase();
        return words.every((w) => hay.includes(w));
      });
      all.sort((a, b) => !!scene.getNode(b.id) - !!scene.getNode(a.id) || when(b) - when(a));
      const found = [...all, ...actors.sort((a, b) => when(b) - when(a))];
      return { total: found.length, nodes: found.slice(0, limit).map((n) => ({ ...brief(n), screen: scene.screenPos(n.id) })) };
    },

    // The actors beside the map (actors.js), each as find has it, with
    // the beams drawn now and the layer's own time for its last frame.
    // Tunnels: the gates drawn for remote actors that reach XenoNet through
    // one, how open each is and where.
    actors() {
      const list = scene.actors().map((a) => ({ ...actorBrief(a), screen: scene.screenPos(a.id), selected: app.selectedId() === a.id }));
      return { count: list.length, beams: scene.actorLayer.beams(), tunnels: scene.actorLayer.tunnels(), layer: scene.actorLayer.stats(), actors: list };
    },

    // The programs waiting for you to allow them as actors, as the
    // attention strip shows them (actor-requests.js): what each asks, who
    // asked, whether its card is up, and whether its Allow is ready for a
    // click yet (it waits a moment after the card shows). Read-only:
    // allowing is yours, so there's no driver method for it, and nothing
    // here points at its button. `canDecide` is false in a window without
    // the key, which knows only how many wait.
    actorRequests() {
      const v = app.actorRequests?.view() ?? { requests: [], gatewayAsks: [], waiting: 0, canDecide: false, off: false };
      const requests = v.requests.map((r) => ({
        id: r.id,
        actor: r.actor,
        name: r.name,
        product: r.product?.id ?? null,
        capabilities: r.capabilities ?? [],
        heartbeatMs: r.heartbeatMs ?? null,
        asker: r.asker ?? null,
        joins: !!r.joins,
        at: r.at,
        expiresAt: r.expiresAt,
        card: !!document.querySelector(`#alerts [data-al-request="${CSS.escape(r.id)}"]`),
        armed: app.actorRequests.armed(r.id),
      }));
      // Sessions' asks for an actor's gateway token, which Allow makes: who
      // asked and when it lapses, never a token, and no method to allow one.
      const gatewayAsks = v.gatewayAsks.map((g) => ({
        id: g.id,
        actor: g.actor,
        name: g.name,
        replaces: !!g.replaces,
        asker: g.asker ?? null,
        at: g.at,
        expiresAt: g.expiresAt,
        card: !!document.querySelector(`#alerts [data-al-request="${CSS.escape(g.id)}"]`),
        armed: app.actorRequests.armed(g.id),
      }));
      return { canDecide: v.canDecide, off: v.off, waiting: v.waiting, requests, gatewayAsks };
    },

    // The Needs you panel (needs-you.js). With no action, the queue it
    // lists, the longest wait first: each item's key, kind (question,
    // permission, actor, request, gateway, a2a, an outside agent that wants
    // you to sign in and whose text is its own words, or requests for how many ask in
    // a window without the key), who, what it waits for, since when (or
    // until when a request lapses), what answers it, whether its row shows
    // and, for a request, whether its Allow is ready. open and close the
    // panel; show, open-app and dismiss answer the item with that key, as
    // its buttons do, and return the state with the queue. Allow and Deny
    // are yours, so there's no action for either.
    async needsYou(action = "read", key, opts) {
      const p = app.needsYou;
      if (!p) throw new Error("This page has no Needs you panel.");
      // What waits on you for a session a guest network reached is shown
      // to an agent driving the window as its kind and fixed words alone.
      const safe = () => {
        const st = p.state();
        return { ...st, items: st.items.map((it) => (it.marked === true || [it.session, it.id, it.nodeId].some((x) => x != null && markedId(String(x))) ? { key: it.key, kind: it.kind, id: it.id, actions: it.actions, title: GUEST_TITLE, marked: true } : it)) };
      };
      if (action === "read") return safe();
      const answers = { show: "show", "open-app": "open", dismiss: "dismiss" };
      let st;
      if (action === "open") st = await act(() => p.open(), opts);
      else if (action === "close") st = await act(() => p.close(), opts);
      else if (answers[action]) {
        if (!p.state().items.some((it) => it.key === key)) throw new Error(`Nothing waits on you by the key "${key}"; needsYou lists them`);
        let res;
        st = await act(async () => (res = await p.act(key, answers[action])), opts);
        if (!res.ok) throw new Error(res.error ?? `${action} didn't work`);
      } else throw new Error("Use read, open, close, show, open-app or dismiss.");
      return { ...st, needsYou: safe() };
    },

    // How each registered actor's token stands, as the Actors panel says it
    // (actor-requests.js), read fresh with the window's key: whether it
    // works, expired or there's none, when it expires, when it was last
    // used (null if never), the words for it, and what the open panel's
    // row says (null while it isn't showing). Never a token: the page has
    // none. `canSee` is false in a window without the key.
    async actorTokens() {
      const v = (await app.actorTokens?.refresh()) ?? { canSee: false, off: false, tokens: [] };
      const now = Date.now();
      const rowOf = (id) => document.querySelector(`[data-ac-actors] > li[data-key="${CSS.escape(id)}"] [data-ac-token-state]`)?.textContent ?? null;
      const tokens = v.tokens.map((t) => ({ actor: t.actor, state: t.state, expiresAt: t.expiresAt ?? null, usedAt: t.usedAt ?? null, words: tokenWords(t, now), row: rowOf(t.actor) }));
      return { canSee: v.canSee, off: v.off, tokens };
    },

    // What each registered actor's grant reaches, as the Actors panel shows
    // it (scope-panel.js), read fresh with the window's key: its sessions
    // scope (selector, expiresAt, expired) or null, its allow scope
    // (sessions "all" or ids, kinds, until) or null, and what its row
    // says. "open" opens the Scope view for `arg.actor` with its fields
    // filled from `arg` ({ selector, sessionDays, allowAll, allowList,
    // kinds, allowDays }) and gives the view: what's typed, what it says
    // now, and `at`, where Set, Take away, End and each kind's toggle are.
    // "view" reads the open view again. Setting and narrowing are yours:
    // clicks at `at`, which only the demo and test instances let the
    // control channel make. `canSee` is false in a window without the key.
    async actorScopes(action = "read", arg = null, opts) {
      const a = app.actorScopes;
      if (!a) throw new Error("This page has no Actors panel.");
      const rowOf = (id) => document.querySelector(`[data-ac-actors] > li[data-key="${CSS.escape(id)}"] .ac-scope-state`)?.textContent.replace(/Scope…$/, "").trim() ?? null;
      if (action === "read") {
        const v = await a.read();
        return { ...v, scopes: v.scopes.map((x) => ({ ...x, row: rowOf(x.actor) })) };
      }
      if (action === "view") return { view: a.view() };
      if (action === "open") {
        const { actor, ...fill } = arg ?? {};
        if (!actor) throw new Error("Say which actor: { actor: \"actor:<slug>\" }.");
        const st = await act(() => a.open(actor, fill), opts);
        return { ...st, view: a.view() };
      }
      throw new Error("Use read, open or view.");
    },

    // The A2A agents XenoNet calls for its sessions, as the Actors panel
    // lists them (a2a-out-panel.js), read fresh with the window's key: the
    // host each is called at, who may hand it work and until when, and its
    // latest delegations with their states; never its token, and not what
    // it says, which Needs you has. "open" opens the form that adds one,
    // with `arg`'s { card, privateHost } typed in; "view" reads the open
    // form: its step (card, or approve once the card is fetched), what's
    // typed, the error it shows, and `at`, where its buttons are. Fetching
    // a card and approving an agent are yours: clicks at `at`, which only
    // the demo and test instances let the control channel make. `canSee`
    // is false in a window without the key.
    async outboundAgents(action = "read", arg = null, opts) {
      const a = app.outboundAgents;
      if (!a) throw new Error("This page has no Actors panel.");
      if (action === "read") {
        const agents = await a.read();
        const rowOf = (id) => document.querySelector(`[data-ac-ao] > li[data-key="${CSS.escape(id)}"] .ac-main`)?.innerText.replace(/\s+/g, " ").trim() ?? null;
        return { canSee: !!agents, agents: (agents ?? []).map((x) => ({ id: x.id, name: x.name, interface: x.interface, agents: x.agents, projects: x.projects, until: x.until, delegations: x.delegations.map(({ id, agent, state, at }) => ({ id, agent, state, at })), row: rowOf(x.id) })) };
      }
      if (action === "view") return { view: a.view() };
      if (action === "open") {
        const st = await act(() => a.open(arg ?? {}), opts);
        return { ...st, view: a.view() };
      }
      throw new Error("Use read, open or view.");
    },

    // Remote actors' connections, as the Actors panel shows them
    // (remote-panel.js), read fresh with the window's key: whether cloud
    // access is on, and each connection's actor, state, projects (how
    // many), whether labels go, its data mode, expiry and whether an
    // adapter is connected, with what the open panel's row says. Read-only:
    // pairing, widening, revoking and turning access on or off are yours,
    // so there's no driver method for any of them. `canSee` is false in a
    // window without the key. `tunnels`: whether tunnel-client is here, and
    // each tunnel XenoNet can run, with its state; never a key.
    async remoteConnections() {
      const v = (await app.remoteConnections?.refresh()) ?? { canSee: false, off: false, disabled: false, connections: [] };
      const rowOf = (grant) => document.querySelector(`[data-ac-remote] > li[data-key="${CSS.escape(grant)}"] .ac-live`)?.textContent.trim() ?? null;
      return {
        canSee: v.canSee,
        off: v.off,
        disabled: v.disabled,
        connections: v.connections.map((x) => ({ grant: x.grant_id, actor: x.actor_id, label: x.label, state: x.state, projects: x.projects.length, labels: x.labels, dataMode: x.data_mode, expiresAt: x.expires_at, bridge: x.bridge, transport: x.transport_kind, row: rowOf(x.grant_id) })),
        tunnels: v.tunnels ? { client: v.tunnels.client, store: v.tunnels.store, tunnels: v.tunnels.tunnels.map((t) => ({ grant: t.grant, tunnelId: t.tunnel_id, key: t.key, autostart: t.autostart, state: t.state, why: t.why, profile: t.profile?.name ?? null })) } : null,
      };
    },

    // About what today's work would cost, by app and by actor, and what
    // OpenRouter's key has spent, as Token use shows them (telemetry.js):
    // `byActor` is GET /api/spend's breakdown, and `actors` the rows the
    // panel draws of it. "refresh" reads them again; "more" and "fewer"
    // open and fold the actors past the first few. Changes nothing else.
    async spend(action = "read") {
      if (action === "refresh") await app.refreshSpend?.();
      else if (action === "more" || action === "fewer") app.expandActorSpend?.(action === "more");
      else if (action !== "read") throw new Error(`Unknown spend action: ${action}`);
      return app.spend?.() ?? null;
    },

    // The narrow screen's sheet of panels (sheets.js): with no argument,
    // which is open and whether the screen is narrow; with a tab's id
    // (sessions, activity, filters, load, tokens, link, legend), opens it;
    // with "" or null, closes it.
    sheet: (id, opts) => (id === undefined ? app.sheet?.() : act(() => app.sheet?.(id ?? ""), opts)),

    // This computer's load as the system panel shows it (system-panel.js):
    // whether it shows, the CPU, memory and GPU, where the GPU's figures
    // come from, how much history it has, and its text. In network mode,
    // also its title (Machines), the network's sums, each machine's part of
    // each (network) and each machine (hosts). Read-only.
    system() {
      return app.system?.() ?? null;
    },

    // The Machines view (machines.js): with no options, how it stands.
    // `open` opens it (at a machine: its key, @here or an id), `filter`
    // ({ machines: [keys], platform, gpu, online }) filters it, its
    // machines being the Filters chips, `sort` sorts it (name, cpu, gpu,
    // ram, seen), `view` shows cards or table, and `close` closes it.
    // Returns its state once the view has settled.
    async machines({ open, at = null, filter, sort, view, close } = {}, opts) {
      const m = app.machines;
      if (!m) throw new Error("This page has no Machines view.");
      if (close) {
        const st = await act(() => m.close(), opts);
        return { ...st, machines: m.state };
      }
      let st = null;
      if (open || at) st = await act(() => m.open(at), opts);
      if (filter || sort != null || view != null) {
        if (!m.isOpen) throw new Error("Open the Machines view first: machines({ open: true })");
        st = await act(() => m.set({ filter, sort, view }), opts);
      }
      return { ...(st ?? {}), machines: m.state };
    },

    // Spotify as the chip shows it (spotify-ui.js): whether it's connected,
    // what's playing, whether XenoNet's music has stepped aside, and the
    // chip's text. Read-only: connecting and playing are yours.
    spotify() {
      return app.spotify?.() ?? null;
    },

    // Sounds placed on the map lately (ambient.js, sound-space.js): each
    // one's kind, where (by id), how loud and from which side, and whether
    // it played, noted while sound waits for a click too; and the mode.
    sound() {
      return app.sound?.() ?? null;
    },

    // The activity feed as it shows now, newest first: each line's kind, who
    // it's about (a session's id, or an actor's), its title and its words.
    feed({ limit = 20 } = {}) {
      const lines = [...document.querySelectorAll("#feed > li")].slice(0, Math.max(1, Number(limit) || 20));
      // The title's words, without the mark an actor's line carries or the
      // machine's label (its own field, so it never runs into the title).
      const title = (el) => [...(el?.childNodes ?? [])].filter((n) => !n.classList?.contains("ev-actor") && !n.classList?.contains("host-tag")).map((n) => n.textContent).join("").trim();
      const machine = (el) => {
        const tag = el?.querySelector(".host-tag");
        return tag ? { host: tag.firstChild?.textContent.trim() ?? "", ...(tag.classList.contains("here") ? { here: true } : {}) } : {};
      };
      return {
        ...app.hud?.feedState(),
        lines: lines.filter((li) => !li.dataset.guest).map((li) => ({
          kind: li.dataset.kind ?? [...li.classList].find((c) => c !== "ev" && c !== "fresh") ?? null,
          ...(li.dataset.actor ? { actor: li.dataset.actor } : li.dataset.id ? { session: li.dataset.id } : {}),
          ...machine(li.querySelector(".ev-title")),
          ...(markedId(li.dataset.id ?? "")
            ? { title: GUEST_TITLE, detail: "", marked: true }
            : { title: title(li.querySelector(".ev-title")), detail: li.querySelector(".ev-detail")?.textContent.trim() ?? "" }),
          at: Number(li.dataset.ts) || null,
        })),
      };
    },

    // Select a node by id (null clears the selection). A project, Codex
    // project or folder gathers its sessions around it.
    select: (id, opts) => act(() => app.select(known(id) ?? null), opts),
    // Esc: from a gathered session to its project, then out.
    back: (opts) => act(() => app.back(), opts),
    // ↓ / ↑: the next or previous gathered node.
    step: (by = 1, opts) => act(() => app.step(by), opts),
    // R: frame the whole map.
    reset: (opts) => act(() => scene.reset(), opts),
    // The hover highlight and label, as if the pointer were over the node.
    hover: (id, opts) => act(() => scene.hover(id ? nodeOf(known(id)) : null), { settle: false, ...opts }),

    async updates(action = "status", value) {
      await app.updates.open();
      return action === "status" ? app.updates.state : app.updates.action(action, value);
    },
    // Background service (src/background.js): "status" opens it and reads
    // whether the service starts at login, "offer" shows the setup offer if
    // it's due, and "dismiss" answers that Not now. Turning it on or off is
    // yours, so the driver doesn't, as it doesn't press Allow.
    async background(action = "status") {
      const b = app.background;
      if (action === "status") {
        await b.open();
        await panelStill();
        return b.state;
      }
      if (action === "offer") {
        const shown = await b.offer();
        if (shown) await panelStill();
        return { shown, ...b.state };
      }
      if (action === "dismiss") {
        await b.dismiss();
        return b.state;
      }
      throw new Error(`background takes status, offer or dismiss, not ${action}`);
    },
    // The network across machines (network.js): Network settings and Add
    // a machine. "read" (the default) says how it stands without opening
    // anything: whether this machine is in a network and how it stands in
    // it, each machine with its agents, what waits on you and what's held
    // for it, the invites open, a roster mismatch and the titles-only
    // setting, and, while the panel shows the join line, whether it shows
    // masked (never the code). "open" shows the panel, "start" and "join" its forms, "add"
    // Add a machine with { host, window } filled in, "publish" Publish a
    // service with { name, target, paths, hosts } filled in, "devices",
    // "services" and "context" the panel scrolled to Your devices,
    // Services or Shared context (Xenolith's ask for a grant, at.ctxAllow
    // and at.ctxDeny, the grant you gave, at.ctxRevoke, and its spaces'
    // entries you sign, at.ctxSign), "pick"
    // shows another of this machine's networks ({ network }: its id), and
    // "close" closes it;
    // "refresh" reads it again, and "served" gives GET /api/net/state as
    // the window reads it. Making the line, starting, joining,
    // removing, replacing, approving, revoking a device (at.revoke, then
    // at.revokeYes), publishing (at.publish) and the setting are yours: clicks where the
    // answer's `at` points, which only the demo and test instances let the
    // control channel make.
    async network(action = "read", arg = null, opts) {
      const n = app.network;
      if (!n) throw new Error("This page has no Network panel.");
      if (action === "read") return n.driverState();
      if (action === "refresh") return (await n.refresh(), n.driverState());
      // The state as the service serves it to this window, which is the
      // owner's: the window's key goes with it.
      if (action === "served") return n.served();
      let st;
      if (action === "open") st = await act(() => n.open(), opts);
      // In a network, or with a machine or prompt, start is Start a
      // session; on its own, Start a network's form.
      else if (action === "start" && (arg || n.state.network)) st = await act(() => n.startSession(arg ?? {}), opts);
      else if (action === "start" || action === "join") st = await act(() => n.open(action), opts);
      else if (action === "add") st = await act(() => n.addMachine({ host: arg?.host ?? "", window: !!arg?.window }), opts);
      else if (action === "publish") st = await act(() => n.publishService(arg ?? {}), opts);
      else if (action === "devices" || action === "services" || action === "context") st = await act(() => n.reveal(action), opts);
      else if (action === "pick") st = await act(() => n.open().then(() => n.pickNetwork(arg?.network ?? arg)), opts);
      else if (action === "close") st = await act(() => n.close(), opts);
      else throw new Error("Use read, refresh, served, open, start, join, add, publish, devices, services, context, pick or close.");
      return { ...st, network: n.driverState() };
    },
    // Start a session (network.js): the box, on a machine (`host`, this one
    // when left out), with the folder, app, mode and prompt filled in.
    // Start is yours: a click at network.session.at.send once it's armed,
    // which only the demo and test instances let the control channel make.
    async startSession(arg = {}, opts) {
      const n = app.network;
      if (!n) throw new Error("This page has no Network panel.");
      const st = await act(() => n.startSession(arg ?? {}), opts);
      return { ...st, network: n.driverState() };
    },
    // The box that messages a session as you (one of this machine's, or
    // another machine's by its agt_) or an actor, opened with
    // `text` in it. Send is yours: a click at the answer's message.sendAt,
    // which only the demo and test instances let the control channel make.
    // message() reads how the box and the last message stand, never their
    // words.
    async messageAs(to, text = "", opts) {
      if (typeof to !== "string" || !to) throw new Error("say who to message: a session's id, or its agt_ for another machine's");
      const st = await act(() => app.messageTo(to, { text: String(text ?? "") }), opts);
      return { ...st, message: app.message() };
    },
    message: () => app.message?.() ?? null,
    // The palette's commands; `yours` marks one the control channel runs only
    // in the demo and test instances (electron/trust.js).
    commands: () => app.commands.map(({ id, label, key, yours }) => ({ id, label, ...(key ? { key } : {}), ...(yours ? { yours } : {}) })),
    async refusals(action = "open", value, opts) {
      const st = await act(() => app.refusals.action(action, value), opts);
      return { ...st, refusals: app.refusals.state };
    },
    // The Intents view (intents.js): open, refresh, select an intent by
    // its id, draft the form ({ goal, target, project, app, hours }), close.
    // Making and cancelling sign as the person, so there's no action for
    // them: the person clicks.
    async intents(action = "open", value, opts) {
      const st = await act(() => app.intents.action(action, value), opts);
      return { ...st, intents: app.intents.state };
    },
    async integrations(action = "open", value, opts) {
      // Review and file only browse cached text; retrieval and export stay
      // in the owner's window like sandbox launch and deletion.
      const st = await act(() => app.integrations.action(action, value), opts);
      return { ...st, integrations: app.integrations.state };
    },
    // Runs a command from the palette (⌘K / Ctrl+K) by id; commands() lists them.
    command(id, opts) {
      const cmd = app.commands.find((c) => c.id === id);
      if (!cmd) throw new Error(`no command "${id}"; commands lists them`);
      return act(() => cmd.run(), opts);
    },
    // A session's stats (stats.js): opens the panel, waits for its numbers
    // and returns them in brief with the state.
    async stats(id, opts) {
      const n = nodeOf(known(id));
      if (n.kind !== "session") throw new Error(`"${id}" isn't a session; stats are a session's`);
      const st = await act(() => app.stats.open(n), opts);
      const d = app.stats.data;
      return { ...st, stats: d ? { cost: d.totals.cost, tokens: d.totals.tokens, calls: d.totals.calls, turns: d.turns.length, models: d.models.map((m) => m.model), tools: d.tools.length } : null };
    },
    // Renames a session, as typing a name over its title in the inspector
    // would: the name is saved in its own app (src/shared/rename.js), so Claude
    // Code, Claude desktop or Codex shows it too. Returns the state, with
    // `renamed`: the name as saved, where it went and anything to know.
    async rename(id, title, opts) {
      const n = nodeOf(known(id));
      if (n.kind !== "session") throw new Error(`"${id}" isn't a session; only sessions are renamed`);
      let done = null;
      const st = await act(async () => (done = await app.rename(n.id, String(title ?? ""))), opts);
      if (!done.ok) throw new Error(done.error);
      return { ...st, renamed: { title: done.title, saved: done.saved, note: done.note, demo: done.demo } };
    },
    // The selected run in a cell, as its inspector panel draws it
    // (cell-run.js): its state, the last message, what it was denied, the
    // files it changed, whether the diff is open and its text, what an
    // apply said, and where its buttons are. `diff` opens or closes the
    // Diff view and waits for the service's answer. Apply and Discard are
    // yours alone, so there's no action for either: `at` says where their
    // buttons are, and the demo and test instances' control channel presses
    // them as a click.
    async cellRun(action = "read", opts) {
      const id = app.selectedId();
      const n = id && nodeOf(id);
      if (!n || n.runsIn !== "cell") throw new Error("select a run in a cell first: find with a query for its project, then select its session");
      const panel = () => document.querySelector("#insp-cell");
      const button = (name) => panel()?.querySelector(`[data-cell-action="${name}"]`) ?? null;
      const text = (sel) => [...(panel()?.querySelectorAll(sel) ?? [])].map((e) => e.textContent);
      if (action === "diff") {
        const b = button("diff");
        if (!b) throw new Error("this run has no diff to open: it is still running or changed nothing");
        const wasOpen = b.textContent === "Hide diff";
        await act(() => b.click(), opts);
        // The service's answer comes after the press.
        if (!wasOpen) {
          for (let i = 0; i < 100 && !panel()?.querySelector(".cell-diff, .cell-text.pressure, .cell-sec .dim"); i++) await new Promise((r) => setTimeout(r, 50));
        }
      } else if (action !== "read") throw new Error(`cellRun takes read or diff, and not ${action}`);
      const at = {};
      for (const name of ["diff", "apply", "apply-confirm", "discard", "discard-confirm", "cancel", "apply-rest"]) {
        const r = button(name)?.getBoundingClientRect();
        if (r?.width) at[name] = { x: Math.round(r.x + r.width / 2), y: Math.round(r.y + r.height / 2) };
      }
      const section = (title) => [...(panel()?.querySelectorAll(".cell-sec") ?? [])].find((s) => s.querySelector(".panel-title")?.textContent.startsWith(title));
      return {
        id: n.cell?.id ?? null,
        state: panel()?.querySelector(".cell-state")?.textContent.trim() ?? null,
        asked: section("Asked")?.querySelector(".cell-text")?.textContent ?? null,
        last: section("Last message")?.querySelector(".cell-text")?.textContent ?? null,
        denied: [...(section("Denied")?.querySelectorAll(".tag") ?? [])].map((e) => e.textContent),
        files: [...(section("Files it changed")?.querySelectorAll("li") ?? [])].map((li) => ({ kind: li.querySelector(".tag")?.textContent ?? null, path: li.querySelector("code")?.textContent ?? null })),
        diff: panel()?.querySelector(".cell-diff") ? { open: true, files: [...panel().querySelectorAll(".cell-file")].map((f) => ({ path: f.querySelector("code")?.textContent ?? null, text: f.querySelector(".cell-diff")?.textContent ?? "" })) } : { open: false, files: [] },
        said: text(".cell-said > div"),
        error: panel()?.querySelector(".cell-run > .cell-text.pressure")?.textContent ?? null,
        // Whether any element in the panel was made from the cell's own text.
        elements: [...(panel()?.querySelectorAll("*") ?? [])].map((e) => e.tagName.toLowerCase()).filter((t, i, a) => a.indexOf(t) === i).sort(),
        at,
      };
    },
    // What you've done in the console, as steps (oplog.js), oldest first;
    // xenonet script record saves them, xenonet script run plays them again.
    ops: () => app.ops(),
    clearOps: () => (app.clearOps(), { cleared: true }),
    // A film of the day (film.js): starts it and returns at once; state()
    // says how far it has got (overlays.film: title, playing, end, or false).
    // `seconds` is how long the day plays; `reveal` ({ names, tokens })
    // what the film shows beyond the star names.
    film({ seconds, reveal = {} } = {}) {
      if (app.film.state !== "idle") throw new Error("a film is already playing");
      seconds = Number(seconds) || undefined;
      app.film.play({ seconds, reveal: { names: !!reveal.names, tokens: !!reveal.tokens } }).catch((err) => app.errors.push({ message: `film: ${err.message}`, source: "film", ts: Date.now() }));
      return { started: true, seconds: seconds ?? null };
    },
    stopFilm: (opts) => act(() => app.film.stop(), opts),
    // A poster of the day (export-panel.js, poster.js): renders it now at
    // `size` (story, portrait, card or wide), revealing what `reveal` turns
    // on, and says what it drew (`lines`) and how big the PNG is; `save`
    // saves it as the panel's Save PNG does. The panel itself opens with
    // command("poster"); exportPanel() says what it has picked.
    poster: (opts) => app.exportPanel.render(opts ?? {}),
    exportPanel: () => app.exportPanel.state(),
    // The map's own labels as they read now (scene.js, labelTexts), and
    // whether an export has them redacted: star names on projects, groups,
    // folders, pages, shared systems and machines, and none on sessions
    // (src/shared/export-labels.js), as while a film plays.
    labels: () => ({ redacted: !!scene.redaction, labels: scene.labelTexts() }),
    // Opens the palette with `text` typed in, or closes it with null.
    palette: (text = "", opts) => act(() => (text == null ? palette.close() : palette.open(text)), { settle: false, ...opts }),

    // The identity chips under Filters, as the page shows them (masked while
    // identities are hidden), keyed for filterIdentities.
    identities() {
      const ids = app.identities;
      if (!ids) return { masked: false, filter: [], chips: [] };
      const chips = ids.groups.filter((g) => !g.hidden).map((g) => ({ key: g.key, label: ids.groupLabel(g), kinds: [...g.kinds], named: !!g.name, ...ids.reachOf(g.key) }));
      return { masked: ids.masked, filter: ids.selected, shownSessions: ids.shownSessions, chips };
    },
    // Shows only these identities' sessions and projects; [] shows all.
    filterIdentities: (keys = [], opts) => act(() => app.identities.setSelected(Array.isArray(keys) ? keys : [keys]), opts),
    // Hides identities ("GitHub A", "Claude B"…) or shows them.
    maskIdentities: (on = true, opts) => act(() => app.identities.setMasked(!!on), opts),
    // The toggles under Filters, on or off by name ({ grok: false }), as a
    // click on each would set them.
    filters: (set = {}, opts) => act(() => Object.entries(set ?? {}).forEach(([name, on]) => app.hud.setFilter(name, on)), opts),

    // The projects folder XenoNet reads (crates/xenonet-state/src/workspace.rs): its path, where
    // that comes from (source: env for XENONET_PROJECTS_DIR, chosen or
    // default) and its last scan.
    root: () => app.root.get(),
    // What XenoNet would find in a folder (a full path, or one starting with
    // ~), without reading it: why it can't, or how many projects and groups.
    checkRoot: (path) => app.root.check(path),
    // Reads another folder, as Use this folder does (null: back to the
    // default), and returns once the map shows it and the view has settled,
    // with the folder as `root`. The layout, rules and Codex's picks stay
    // with each folder, so going back brings them back.
    async setRoot(path, opts) {
      let root = null;
      const st = await act(async () => {
        root = await app.root.use(path ?? null);
        // The new map comes over the event stream, a moment after the answer.
        const shows = () => app.graph()?.nodes.find((n) => n.id === "core")?.path === root.path;
        for (const end = performance.now() + 15000; !shows(); await frame()) if (performance.now() > end) throw new Error(`the map didn't show ${root.path} within 15 s`);
      }, opts);
      return { ...st, root };
    },
    // The folders each app is read from (app-folders.js): its own, the ones
    // you named and others that look like one. "read" says them without
    // opening anything; "open" opens App folders, and the answer then has
    // where its buttons are (`at`). Adding and removing a folder are yours,
    // as `xenonet folders add` is refused from a session, so there's no
    // action for either: the demo and test instances' control channel
    // clicks them.
    async appFolders(action = "read") {
      if (!["read", "open"].includes(action)) throw new Error(`appFolders takes read or open, not ${action}`);
      if (action === "open") {
        await app.appFolders.open();
        await panelStill();
      }
      return app.appFolders.state();
    },

    // How often the map draws (render-budget.js), as state() says, with
    // the frames it drew over the next `ms` and the rate that makes.
    async render({ ms = 1000 } = {}) {
      const before = scene.drawingState(), t0 = performance.now();
      const rates = new Set();
      const watch = setInterval(() => rates.add(scene.drawingState().fps), 50);
      await new Promise((r) => setTimeout(r, ms));
      clearInterval(watch);
      const now = scene.drawingState();
      const drawn = now.frames - before.frames;
      // `rates`: the frame rates kept meanwhile, sampled; `forcedDrawn`:
      // frames drawn out of turn, for a change that had to show at once.
      return { ...renderState(), drawn, forcedDrawn: now.forced - before.forced, rates: [...rates].map((r) => (Number.isFinite(r) ? r : null)), perSecond: Math.round((drawn / ((performance.now() - t0) / 1000)) * 10) / 10 };
    },

    // How the console draws its panels, as state().look says; and plain
    // panels on or off (solid, without the glass blur behind them, a large
    // share of a visible frame's GPU time), as the palette's switch does,
    // kept for this window. Returns the state once the view has settled.
    look: () => app.look.get(),
    plainPanels: (on = true, opts) => act(() => app.look.plainPanels(yes(on)), opts),

    // Holds every ambient animation still, CSS included, for screenshots.
    async still(on = true) {
      scene.setStill(on);
      document.body.classList.toggle("still", !!on);
      // Until the map has drawn a frame that way, which takes a second or
      // two in software: where things are on screen comes from it.
      scene.wake();
      await drawn();
      await frame();
      return scene.still;
    },

    // The themes (themes-ui.js): each one's id, name and whether it's
    // built in, and the one in use, fresh from the server.
    async themes() {
      await app.themes.load();
      return { current: app.themes.current, drawn: themeState().id, preview: themeState().preview, themes: app.themes.list.map(({ id, name, about, builtIn, replacesBuiltIn }) => ({ id, name, about, builtIn, ...(replacesBuiltIn ? { replacesBuiltIn } : {}) })) };
    },
    async mcp(id, opts) {
      const node = nodeOf(known(id));
      if (!node || !["resource", "wiki"].includes(node.kind)) throw new Error("choose an MCP shared system or the shared context");
      return act(async () => { await app.select(node.id); await app.hud.mcp.open(node); }, opts);
    },
    mcpTab: (tab, opts) => act(() => app.hud.mcp.tab(tab), opts),
    mcpSearch: (query, opts) => act(() => app.hud.mcp.search(query), opts),
    environments: async () => { await app.environments.load(); return { current: environmentState().inUse, environments: app.environments.list }; },
    environment: (id, opts) => act(() => app.environments.set(id), opts),
    previewEnvironment: (id, opts) => act(() => app.environments.preview(id), opts),
    keepEnvironment: (opts) => act(() => app.environments.keep(), opts),
    revertEnvironment: (opts) => act(() => app.environments.revert(), opts),
    environmentPicker: (opts) => act(() => app.environments.open(), opts),
    // Uses a theme in every window, as Theme: in the palette does, and
    // returns once it's drawn and the view has settled. No reload.
    theme: (id, opts) => act(() => app.themes.set(id), opts),
    // Shows a theme in this window alone, to look at; keepTheme makes it
    // the one in use, revertTheme goes back.
    previewTheme: (id, opts) => act(() => app.themes.preview(id), opts),
    keepTheme: (opts) => act(() => app.themes.keep(), opts),
    revertTheme: (opts) => act(() => app.themes.revert(), opts),
    // "Theme…" in the palette: opens the switcher, or with false closes it
    // as Esc does, putting the theme in use back.
    themeSwitcher: (open = true, opts) => act(() => (yes(open) ? app.themes.switcher.show() : app.themes.switcher.cancel()), opts),
    // ↓ (by 1) or ↑ (by -1) in the switcher, opening it first: shows the
    // theme it lands on in this window alone, and returns once it's drawn.
    // keepTheme then keeps it, as Enter does; revertTheme puts the old one
    // back, as Esc does.
    async stepTheme(by = 1, opts) {
      if (!app.themes.switcher.isOpen) await app.themes.switcher.show();
      return act(() => app.themes.switcher.step(Number(by) || 1), opts);
    },
    // The gallery: opens it, looking at theme `id` if given, or with false
    // closes it, putting the theme in use back.
    themeGallery: (open = true, opts) => act(() => (!yes(open) ? app.themes.gallery.hide() : app.themes.gallery.show(typeof open === "string" && open !== "true" && open !== "on" ? open : undefined)), opts),
    // Looks at a card in the gallery (opening it), as pointing at it does:
    // the theme is drawn in this window alone.
    focusTheme(id, opts) {
      if (!app.themes.list.some((t) => t.id === id)) throw new Error(`there's no theme called ${id}; themes lists them`);
      return act(() => (app.themes.gallery.isOpen ? app.themes.gallery.focus(id) : app.themes.gallery.show(id)), opts);
    },
    // "Make your own" in the gallery (opening it): a copy of the theme
    // looked at, saved as a file of yours, which is then the one in use.
    async makeTheme(opts) {
      if (!app.themes.gallery.isOpen) await app.themes.gallery.show();
      let made = null;
      const st = await act(async () => (made = await app.themes.gallery.make()), opts);
      if (!made) throw new Error("couldn't make a theme of your own; logs says why");
      return { ...st, made };
    },

    // Other machines on the map (hosts.js: your network's, from their
    // presence): each host with how it stands, its node and where that is on screen, its
    // constellation, and the machines' chips under Filters with the ones
    // picked; the bridges between checkouts of one repo, drawn or not.
    hosts() {
      const graph = app.graph();
      const drawn = scene.hosts();
      const node = (id) => nodeOf(`@${id}:core`);
      const list = (graph?.hosts ?? []).map((x) => {
        const n = node(x.id);
        const c = drawn.constellations.find((k) => k.host === x.id);
        return { ...x, node: n ? n.id : null, drawn: !!scene.getNode(`@${x.id}:core`), screen: n ? scene.screenPos(n.id) : null, stale: !!n?.stale, constellation: c ? { at: c.at, radius: c.radius, nodes: c.nodes } : null };
      });
      return { self: graph?.self ?? null, hosts: list, bridges: drawn.bridges, filter: app.hosts?.selected ?? [], chips: app.hosts?.chips() ?? [] };
    },
    // Shows only these machines' work: host ids, and "@here" (or this
    // XenoNet's own id) for this machine; [] shows every machine's.
    filterHosts: (keys = [], opts) => act(() => app.hosts.setSelected(Array.isArray(keys) ? keys : [keys]), opts),

    // Where a node is on screen, in CSS pixels; null if it isn't drawn.
    screenPos: (id) => scene.screenPos(known(id)),
    errors: () => app.errors.slice(),
  };
}
