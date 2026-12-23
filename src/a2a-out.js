// The A2A agents XenoNet calls for its sessions (docs/guide/actors.md,
// "Handing work to an A2A agent"; crates/xenonet-service/src/a2a/outbound.rs),
// as this window has them, read with its key: what you approved for each,
// its latest delegations, and which of them wait for you to sign in
// somewhere. The Actors panel lists them (a2a-out-panel.js), and Needs you
// and the attention strip show the ones that wait.
//
// What an agent asks is its own words, from outside XenoNet: shown as the
// agent's, as text and never as a link.
import { escapeHtml as h } from "./format.js";

const DISMISSED = "xenonet.a2aDismissed";

// `calls` are the window's (createWindowCalls); `onChange()` hears each
// time what's here is read again.
export function createA2aOut({ calls, onChange = () => {}, storage = globalThis.localStorage, now = Date.now }) {
  let agents = null; // null until read, or in a window without the key
  // Questions you put away, by delegation: kept with the question, so the
  // agent asking something else shows again.
  let dismissed = {};
  try {
    dismissed = JSON.parse(storage.getItem(DISMISSED) ?? "{}") ?? {};
  } catch {}

  function take(r) {
    agents = r?.ok && Array.isArray(r.data?.outbound) ? r.data.outbound : r?.code === "unreachable" ? agents : null;
    onChange();
    return r;
  }
  const refresh = async () => (take(await calls.call("GET", "/api/a2a/outbound")), agents);

  // The delegations that wait for you to sign in. One whose agent's time
  // ran out isn't: nothing here could read on once you had.
  const waits = () =>
    (agents ?? [])
      .filter((a) => a.until > now())
      .flatMap((a) => a.delegations.filter((d) => d.state === "asks-person" && dismissed[d.id] !== d.question).map((d) => ({ id: d.id, actor: a.id, name: a.name, session: d.agent, text: d.question ?? "", since: d.at })));

  function dismiss(id) {
    const asked = (agents ?? []).flatMap((a) => a.delegations).filter((d) => d.state === "asks-person");
    // Only what still waits is worth remembering.
    dismissed = Object.fromEntries(asked.filter((d) => d.id === id || dismissed[d.id] !== undefined).map((d) => [d.id, d.id === id ? d.question : dismissed[d.id]]));
    try {
      storage.setItem(DISMISSED, JSON.stringify(dismissed));
    } catch {}
    onChange();
  }

  return {
    refresh,
    waits,
    dismiss,
    get agents() {
      return agents;
    },
    of: (id) => agents?.find((a) => a.id === id) ?? null,
    card: (card, privateHost) => calls.call("POST", "/api/a2a/outbound/card", { card, ...(privateHost ? { privateHost } : {}) }),
    register: async (body) => {
      const r = await calls.call("POST", "/api/a2a/outbound", body);
      return r.ok ? take(r) : r;
    },
    remove: async (id) => {
      const r = await calls.call("DELETE", `/api/a2a/outbound/${encodeURIComponent(id.replace(/^actor:/, ""))}`);
      return r.ok ? take(r) : r;
    },
  };
}

// What to tell the session once you've signed in, for the message box: in
// XenoNet's own words, with nothing of the agent's.
export const signedInWords = (wait) => `I've signed in where ${wait.actor} asked. Call delegate with actor ${wait.actor} and delegation ${wait.id} to read on.`;

// What it asks, in Needs you. An outside agent could ask for anything, so
// XenoNet's words come first and the agent's are set apart from them.
export const saysHtml = ({ actor, text }) =>
  `<div class="ny-asker">An agent outside XenoNet (<code>${h(actor)}</code>), handed work by a session here. Sign in only where you know the address. XenoNet gives it no credential. It says:</div><blockquote class="ny-says" data-ny-says>${h(text ?? "")}</blockquote>`;
