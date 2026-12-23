// The page's event stream: the link light, and a catch-up after an outage.
// The service sends an event only when something changes, so a page whose
// stream dropped (the service restarted, the machine slept) has missed
// events it will never be sent again: when the stream returns, `resync`
// reads the state afresh.
//
// An EventSource tries again by itself only after a dropped connection: an
// answer that isn't a stream (Desktop's 503 while the service starts, a 401
// before the page has the new service's key) ends it for good. So a stream
// that fails is let go here and another made, a moment later each time.
//
// `behind` says the service came back while the page was still loading: what
// it had read by then may have failed, so the first open catches up too.
const FIRST_MS = 500;
const LAST_MS = 4000;

export function eventStream(url, { state, resync, behind = false, make = (u) => new EventSource(u), later = (fn, ms) => setTimeout(fn, ms), cancel = (t) => clearTimeout(t) }) {
  const listeners = [];
  let source = null;
  let timer = null;
  let wait = FIRST_MS;
  let down = behind;

  function connect() {
    cancel(timer);
    timer = null;
    source?.close();
    const mine = (source = make(url));
    mine.addEventListener("open", () => {
      if (mine !== source) return;
      wait = FIRST_MS;
      state("live");
      if (!down) return;
      down = false;
      resync();
    });
    mine.addEventListener("error", () => {
      if (mine !== source) return;
      down = true;
      state("down");
      mine.close();
      source = null;
      timer = later(connect, wait);
      wait = Math.min(wait * 2, LAST_MS);
    });
    for (const [type, fn] of listeners) mine.addEventListener(type, fn);
  }
  connect();

  return {
    // Heard on this stream and on each one made after it.
    addEventListener(type, fn) {
      listeners.push([type, fn]);
      source?.addEventListener(type, fn);
    },
    // A new stream now, and a catch-up once it's open: what was missed may
    // be more than the stream's own events.
    restart() {
      down = true;
      wait = FIRST_MS;
      connect();
    },
  };
}

// The map and the live state, whole: read again until both come, since the
// service may be starting. Only the newest read answers; one that another
// has overtaken gives null.
export function mapReader({ request = (...a) => globalThis.fetch(...a), sleep = (ms) => new Promise((r) => setTimeout(r, ms)) } = {}) {
  let newest = 0;
  async function get(url, list) {
    const r = await request(url);
    const body = r.ok ? await r.json() : null;
    if (!Array.isArray(body?.[list])) throw new Error(`${url} didn't answer`);
    return body;
  }
  return async () => {
    const mine = ++newest;
    for (let wait = FIRST_MS; ; wait = Math.min(wait * 2, LAST_MS)) {
      const read = await Promise.all([get("/api/graph", "nodes"), get("/api/live", "sessions")]).catch(() => null);
      if (mine !== newest) return null;
      if (read) return read;
      await sleep(wait);
      if (mine !== newest) return null;
    }
  };
}
