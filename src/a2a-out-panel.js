// The A2A agents XenoNet calls (a2a-out.js), in the Actors panel
// (actors-panel.js): a row each, with who may hand it work, until when and
// its latest delegations; and adding one, in two steps. First its card's
// address, which XenoNet fetches and shows; then what you approve: the host
// it's called at when that isn't the card's own, who may hand it work, for
// how long, and its token. Registering asks for your presence.
//
// A card's words are its agent's, so they're escaped, cut short and shown
// as what it says of itself. A token is typed into a field that hides it,
// is read from there once, sent, and never put back into the page. So the
// form's choices change in place: only a new card draws it again.
import { escapeHtml as h, timeAgo } from "./format.js";

const DAY_MS = 24 * 3600e3;
const DAYS = { default: 30, max: 365 };
const SHOWN = 3;
const STATE_WORDS = {
  working: "working",
  done: "done",
  "asks-you": "asked its session a question",
  "asks-person": "waits for you to sign in",
  failed: "failed",
  rejected: "turned down",
  canceled: "canceled",
  lost: "its stream was lost",
};

const cut = (text, n) => {
  const chars = [...String(text ?? "").replace(/\s+/g, " ").trim()];
  return chars.length > n ? `${chars.slice(0, n).join("")}…` : chars.join("");
};
const hostOf = (url) => {
  try {
    return new URL(url).host;
  } catch {
    return "";
  }
};
const plural = (n, one) => `${n} ${one}${n === 1 ? "" : "s"}`;

// Who may hand it work, in words.
export function whoWords(a) {
  if (a.agents === "all" || a.projects === "all") return "any session here";
  const projects = a.projects?.length ? `sessions in ${a.projects.join(", ")}` : "";
  const sessions = a.agents?.length ? plural(a.agents.length, projects ? "other session" : "session") : "";
  return [projects, sessions].filter(Boolean).join(" and ") || "no session";
}

export function untilWords(until, now = Date.now()) {
  const left = until - now;
  if (!(left > 0)) return "ended";
  return left < DAY_MS ? "under a day left" : `${plural(Math.ceil(left / DAY_MS), "day")} left`;
}

// An agent's row. `title(id)` names a session of the map's.
export function outboundRow(a, { canDecide, title = (id) => id }, now = Date.now()) {
  const yours = canDecide ? "" : "disabled";
  const ended = !(a.until > now);
  const all = a.delegations ?? [];
  // The ones that wait for you first, however old.
  const listed = [...all.filter((d) => d.state === "asks-person"), ...all.filter((d) => d.state !== "asks-person")].slice(0, SHOWN);
  const tasks = listed.map((d) => `<div class="ac-ao-task${d.state === "asks-person" && !ended ? " need" : ""}" data-ac-ao-task="${h(d.id)}" data-state="${h(d.state)}">${h(STATE_WORDS[d.state] ?? d.state)} · for «${h(title(d.agent))}» · <span data-since="${h(d.at)}">${timeAgo(d.at, now)}</span></div>`).join("");
  const html = `<li class="ac-row" style="--c:var(--actor)"><span class="ac-dot"></span><div class="ac-main">
      <div class="ac-name"><span class="ac-title">${h(cut(a.name, 80))}</span><span class="ac-what">${h(a.id)} · called at ${h(hostOf(a.interface))}</span></div>
      <div class="ac-meta"><span>${h(whoWords(a))} may hand it work</span><span class="${ended ? "ac-ao-ended" : ""}" data-ac-ao-until>${untilWords(a.until, now)}</span></div>
      ${tasks}
    </div><div class="ac-acts"><button class="act" data-ac-ao-again="${h(a.id)}" title="Look at its card again, for a new end or a card that changed" ${yours}>${ended ? "Renew…" : "Change…"}</button><button class="act" data-ac-ao-remove="${h(a.id)}" title="XenoNet stops calling it, and forgets its token" ${yours}>Remove</button></div></li>`;
  return { key: a.id, sig: html.replace(/<span data-since[^>]*>[^<]*<\/span>/g, ""), live: null, html };
}

// An agent's id from its card's name, as an actor's is from its own.
export const slugFrom = (name) =>
  String(name ?? "")
    .toLowerCase()
    .normalize("NFKD")
    .replace(/[^a-z0-9]+/g, "-")
    .replace(/^-+/, "")
    .slice(0, 32)
    .replace(/-+$/, "");

// Whether a project can be approved by name: the grant takes only names like
// these (xenonet-authz's ids), so a folder called "My App" can't be one.
const nameable = (name) => /^[A-Za-z0-9._:@/+=~-]{1,128}$/.test(name);

// The form before anything's typed; for one that's here already (`a`), as
// you approved it last.
export function newAgent(a = null, now = Date.now()) {
  const list = (v) => (Array.isArray(v) ? v : []);
  return {
    again: a?.id ?? null,
    had: a?.interface ?? null,
    card: a?.card ?? "",
    privateHost: a?.privateHost ?? "",
    shown: null,
    slug: a ? a.id.replace(/^actor:/, "") : "",
    everyone: a?.agents === "all" || a?.projects === "all",
    projects: list(a?.projects),
    sessions: list(a?.agents).join(" "),
    days: a && a.until > now ? Math.max(1, Math.ceil((a.until - now) / DAY_MS)) : DAYS.default,
  };
}

const PRIVATE = (host) => `<label class="ac-field"><span class="ac-k">private host</span><input class="ac-input" data-ac-ao-private data-yours-enter value="${h(host)}" placeholder="none" spellcheck="false" autocomplete="off"><small class="dim">one host on your own network that XenoNet may call for this agent</small></label>`;

// The first step: the card's address.
function cardHtml(d) {
  return `<p class="pj-note">An A2A agent is described by its Agent Card. Give the card's address, or the agent's own, and XenoNet fetches it for you to look at. Nothing is approved yet.</p>
      <div class="ac-form"><label class="ac-field"><span class="ac-k">address</span><input class="ac-input" data-ac-ao-card data-yours-enter value="${h(d.card)}" placeholder="https://agent.example.com" spellcheck="false" autocomplete="off"></label></div>
      <details class="ac-more" ${d.privateHost ? "open" : ""}><summary>More options</summary><div class="ac-form">${PRIVATE(d.privateHost)}</div></details>
      <p class="ac-error bad" data-ac-error hidden></p>
      <p class="pj-note" data-ac-ao-allow hidden><button class="act" data-ac-ao-allow-host data-yours>Allow this host, and look again</button></p>
      <div class="m-foot"><button class="act" data-ac-back>Cancel</button><span class="grow"></span><button class="act primary" data-ac-ao-look data-yours>Look at its card</button></div>`;
}

// The second: what the card says, and what you approve.
function approveHtml(d, { projects = [] }) {
  const c = d.shown;
  const toggle = (attr, label, on) => `<button class="toggle ${on ? "on" : ""}" ${attr} aria-pressed="${on}">${h(label)}</button>`;
  const names = [...new Set([...d.projects, ...projects])];
  const picks = names.filter(nameable);
  const others = names.filter((p) => !nameable(p));
  const skills = (c.skills ?? []).slice(0, 8).map((s) => cut(s, 40));
  const kept = d.again && d.had === c.interface;
  return `<div class="ac-ao-card" data-ac-ao-shown>
        <div class="ac-lead">${h(cut(c.name, 80))}</div>
        <p class="pj-note">Its card says: “${h(cut(c.description, 280)) || "nothing about itself"}”${skills.length ? ` Skills: ${h(skills.join(", "))}.` : ""}</p>
        <p class="pj-note">Card at <code>${h(c.host)}</code>, called at <code>${h(c.interface)}</code></p>
      </div>
      <div class="ac-form">
        ${c.sameHost ? "" : `<div class="ac-field"><span class="ac-k">another host</span><div class="ac-ao-host">${toggle("data-ac-ao-host", `Call it at ${c.interfaceHost}`, false)}</div><small class="bad">It's called at another host than its card's. Allow it only if you know that host is the agent's.</small></div>`}
        <label class="ac-field"><span class="ac-k">id</span><input class="ac-input" data-ac-ao-slug maxlength="32" value="${h(d.slug || slugFrom(c.name))}" ${d.again ? "disabled" : ""} spellcheck="false" autocomplete="off"><small class="dim">sessions call it actor:&lt;id&gt;, in lowercase letters, digits and dashes</small></label>
        <div class="ac-field"><span class="ac-k">work from</span><div class="ac-caps">${toggle("data-ac-ao-everyone", "any session here", d.everyone)}${picks.map((p) => toggle(`data-ac-ao-project="${h(p)}"`, p, d.projects.includes(p))).join("")}${others.map((p) => toggle("disabled", p, false)).join("")}</div><small class="dim">sessions in the projects you pick; none unless you pick some</small>${others.length ? `<small class="dim">a project can be picked only when its name is plain letters, digits and signs like . _ and -, with no space: give another's sessions by id, under More options</small>` : ""}</div>
        <label class="ac-field"><span class="ac-k">for</span><input class="ac-input ac-beat" data-ac-ao-days type="number" min="1" max="${DAYS.max}" step="1" value="${h(d.days)}"><small class="dim">days, ${DAYS.max} at most</small></label>
        <label class="ac-field"><span class="ac-k">its token</span><input class="ac-input" type="password" data-ac-ao-token placeholder="${kept ? "unchanged" : "if the agent gave you one"}" spellcheck="false" autocomplete="off"><small class="dim">kept in your credential store, and sent to this agent alone</small></label>
      </div>
      <details class="ac-more" ${d.sessions || d.privateHost ? "open" : ""}><summary>More options</summary><div class="ac-form">
        <label class="ac-field"><span class="ac-k">and sessions</span><input class="ac-input" data-ac-ao-sessions value="${h(d.sessions)}" placeholder="claude:… codex:…" spellcheck="false" autocomplete="off"><small class="dim">session ids, separated by spaces, whatever their project</small></label>
        ${PRIVATE(d.privateHost)}
      </div></details>
      <p class="pj-note">Sessions you pick can send this agent anything they can read. XenoNet sends it their task and its token, nothing else.</p>
      <p class="ac-error bad" data-ac-error hidden></p>
      <div class="m-foot"><button class="act" data-ac-ao-another>Another card</button><span class="grow"></span><button class="act primary" data-ac-ao-register data-yours title="Asks for your presence">${d.again ? "Approve again" : "Approve"}</button></div>`;
}

export const agentHtml = (d, choices = {}) => (d.shown ? approveHtml(d, choices) : cardHtml(d));

export function removeHtml(a) {
  return `<p class="ac-lead">Remove ${h(cut(a.name, 80))}?</p><p class="pj-note">XenoNet stops calling it and forgets its token and what it was handed. A task it's working on may go on at the agent.</p>
      <div class="m-foot"><button class="act" data-ac-back>Cancel</button><span class="grow"></span><button class="act primary ac-danger" data-ac-ao-remove-yes="${h(a.id)}">Remove</button></div>`;
}

// What's typed and picked in the form, else what was there before. Its
// token isn't among it.
export function readAgent(body, d) {
  const val = (sel, was) => body.querySelector(sel)?.value.trim() ?? was;
  const on = (sel, was) => body.querySelector(sel)?.classList.contains("on") ?? was;
  return {
    ...d,
    card: val("[data-ac-ao-card]", d.card),
    privateHost: val("[data-ac-ao-private]", d.privateHost),
    slug: val("[data-ac-ao-slug]", d.slug),
    hostOk: on("[data-ac-ao-host]", false),
    everyone: on("[data-ac-ao-everyone]", d.everyone),
    projects: d.shown ? [...body.querySelectorAll("[data-ac-ao-project].on")].map((b) => b.dataset.acAoProject) : d.projects,
    sessions: val("[data-ac-ao-sessions]", d.sessions),
    days: val("[data-ac-ao-days]", d.days),
  };
}

// The registration Approve asks for, or why it can't yet. `taken` says
// whether an agent here has the id.
export function registerBody(d, token, taken = () => false) {
  const c = d.shown;
  const sessions = d.sessions.split(/[\s,]+/).filter(Boolean);
  const days = Number(d.days);
  if (!c.sameHost && !d.hostOk) return { error: `It's called at ${c.interfaceHost}, another host than its card's: allow that host, or leave this agent out` };
  if (!/^[a-z0-9-]{1,32}$/.test(d.slug)) return { error: "Its id is lowercase letters, digits and dashes" };
  if (!d.again && taken(`actor:${d.slug}`)) return { error: `actor:${d.slug} is an agent XenoNet calls already: give this one another id, or use Change… on that one` };
  if (!d.everyone && !d.projects.length && !sessions.length) return { error: "Pick whose sessions may hand it work" };
  if (!Number.isFinite(days) || days < 1 || days > DAYS.max) return { error: `It lasts 1 to ${DAYS.max} days` };
  return {
    body: {
      slug: d.slug,
      card: c.card,
      hash: c.hash,
      ...(c.sameHost ? {} : { approveHost: c.interfaceHost }),
      ...(d.privateHost ? { privateHost: d.privateHost } : {}),
      agents: d.everyone ? "all" : sessions,
      projects: d.everyone ? "all" : d.projects,
      days,
      ...(token ? { token } : {}),
    },
  };
}

// The section's views and buttons. The panel lends `ui`, as it does the
// remote connections' (remote-views.js), with its places: projects(), the
// names of this machine's projects.
export function createA2aOutViews(out, ui) {
  let draft = newAgent();

  const html = (v) => (v.name === "a2a-remove" ? removeHtml(out.of(v.id) ?? { id: v.id, name: v.id }) : agentHtml(draft, { projects: ui.projects() }));
  const focus = (body) => body.querySelector("[data-ac-ao-card]")?.focus();

  function start(a = null, fill = {}) {
    draft = { ...newAgent(a), ...fill };
    ui.go({ name: "a2a-agent" });
  }

  // Fetches the card and shows it, or says why not. A host that isn't
  // public has a button beside the refusal, which allows that one alone.
  async function look(t, body) {
    const say = (text) => Object.assign(body.querySelector("[data-ac-error]"), { hidden: false, textContent: text });
    const mine = draft;
    if (!draft.card) return void say("Give its card's address");
    if (!/^[a-z][a-z0-9+.-]*:\/\//i.test(draft.card)) draft.card = `https://${draft.card}`;
    t.disabled = true;
    const r = await out.card(draft.card, draft.privateHost);
    if (ui.view().name !== "a2a-agent" || draft !== mine) return;
    if (!r.ok) {
      ui.sfx("error");
      t.disabled = false;
      say(r.error ?? "XenoNet couldn't read its card");
      const allow = body.querySelector("[data-ac-ao-allow]");
      allow.hidden = r.code !== "private" || !hostOf(draft.card);
      allow.querySelector("button").textContent = `Allow ${hostOf(draft.card)}, and look again`;
      return;
    }
    ui.sfx("select");
    draft = { ...draft, shown: r.data };
    ui.render();
  }

  async function click(t, d, body) {
    if (d.acAoNew !== undefined) return start(), true;
    if (d.acAoAgain) return start(out.of(d.acAoAgain)), true;
    if (d.acAoRemove) return ui.go({ name: "a2a-remove", id: d.acAoRemove }), true;
    if (d.acAoRemoveYes) {
      t.disabled = true;
      const name = out.of(d.acAoRemoveYes)?.name ?? d.acAoRemoveYes;
      await ui.act(() => out.remove(d.acAoRemoveYes), `Removed ${cut(name, 40)}`);
      return ui.go({ name: "list" }), true;
    }
    if (d.acAoLook !== undefined || d.acAoAllowHost !== undefined) {
      draft = readAgent(body, draft);
      if (d.acAoAllowHost !== undefined) body.querySelector("[data-ac-ao-private]").value = draft.privateHost = hostOf(draft.card);
      return await look(t, body), true;
    }
    if (d.acAoAnother !== undefined) {
      draft = { ...readAgent(body, draft), shown: null };
      return ui.render(), true;
    }
    if (d.acAoHost !== undefined || d.acAoEveryone !== undefined || d.acAoProject !== undefined) {
      t.classList.toggle("on");
      t.setAttribute("aria-pressed", t.classList.contains("on"));
      return ui.sfx("toggle"), true;
    }
    if (d.acAoRegister !== undefined) {
      draft = readAgent(body, draft);
      const error = body.querySelector("[data-ac-error]");
      const field = body.querySelector("[data-ac-ao-token]");
      const asked = registerBody(draft, field.value.trim(), (id) => !!out.of(id));
      if (asked.error) return Object.assign(error, { hidden: false, textContent: asked.error }), true;
      t.disabled = true;
      const r = await out.register(asked.body);
      if (!r.ok) {
        ui.sfx("error");
        t.disabled = false;
        return Object.assign(error, { hidden: false, textContent: r.error ?? "That didn't work" }), true;
      }
      ui.sfx("success");
      ui.toast(`Sessions can hand work to actor:${draft.slug}`);
      field.value = "";
      return ui.go({ name: "list" }), true;
    }
    return false;
  }

  // The form as it stands, for the driver: which step, what the card says,
  // the error it shows and where its buttons are. Never its token.
  function state(body, centre) {
    const error = body.querySelector("[data-ac-error]");
    const { card, privateHost, slug, everyone, projects, sessions, days, shown } = readAgent(body, draft);
    return {
      step: shown ? "approve" : "card",
      typed: { card, privateHost, ...(shown ? { slug, everyone, projects, sessions, days } : {}) },
      shown: shown ? { host: shown.host, interface: shown.interface, sameHost: shown.sameHost } : null,
      error: error && !error.hidden ? error.textContent : null,
      at: { look: centre("[data-ac-ao-look]"), allowHost: centre("[data-ac-ao-allow-host]"), host: centre("[data-ac-ao-host]"), register: centre("[data-ac-ao-register]"), another: centre("[data-ac-ao-another]"), back: centre("[data-ac-back]") },
    };
  }

  return { html, focus, start, click, state };
}
