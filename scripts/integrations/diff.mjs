// What differs between a contract snapshot and what a probe reads now, as
// lines a person can act on: "+ methods: thread/fork", "- requests.start.cwd".

// The same data whatever order its keys were written in.
export const canonical = (v) =>
  Array.isArray(v) ? v.map(canonical) : v && typeof v === "object" ? Object.fromEntries(Object.keys(v).sort().map((k) => [k, canonical(v[k])])) : v;

// A contract file's text: an object as sorted JSON, a string as it is.
export const textOf = (content) => {
  const text = typeof content === "string" ? content : JSON.stringify(canonical(content), null, 2);
  return text.endsWith("\n") ? text : `${text}\n`;
};

const plain = (v) => v === null || typeof v !== "object";
const short = (v) => {
  const s = typeof v === "string" ? v : JSON.stringify(v);
  return s.length > 160 ? `${s.slice(0, 157)}...` : s;
};
// The field a list of objects tells its items apart by, if they all have it
// and no two share it.
const keyOf = (list) => ["id", "name", "method", "type", "event", "path", "flag", "key"].find((k) => list.length && list.every((v) => !plain(v) && plain(v[k]) && v[k] != null) && new Set(list.map((v) => v[k])).size === list.length);

function walk(before, after, at, out) {
  const label = at || "(all of it)";
  if (Array.isArray(before) && Array.isArray(after)) {
    if ([...before, ...after].every(plain)) {
      const [was, now] = [new Set(before.map((v) => JSON.stringify(v))), new Set(after.map((v) => JSON.stringify(v)))];
      const [gone, come] = [[...was].filter((v) => !now.has(v)), [...now].filter((v) => !was.has(v))];
      for (const v of gone) out.push(`- ${label}: ${short(JSON.parse(v))}`);
      for (const v of come) out.push(`+ ${label}: ${short(JSON.parse(v))}`);
      if (!gone.length && !come.length && JSON.stringify(before) !== JSON.stringify(after)) out.push(`~ ${label}: the same values in another order, or repeated`);
      return;
    }
    const key = keyOf(before) && keyOf(before) === keyOf(after) ? keyOf(before) : null;
    const named = (list) => Object.fromEntries(list.map((v, i) => [key ? String(v[key]) : `[${i}]`, v]));
    return walk(named(before), named(after), at, out);
  }
  if (plain(before) || plain(after) || Array.isArray(before) !== Array.isArray(after)) {
    if (JSON.stringify(before) !== JSON.stringify(after)) out.push(`~ ${label}: ${short(before)} -> ${short(after)}`);
    return;
  }
  for (const k of [...new Set([...Object.keys(before), ...Object.keys(after)])].sort()) {
    const next = at ? `${at}.${k}` : k;
    const [had, has] = [Object.hasOwn(before, k), Object.hasOwn(after, k)];
    if (had && has) walk(before[k], after[k], next, out);
    else out.push(`${has ? "+" : "-"} ${next}${plain(has ? after[k] : before[k]) ? `: ${short(has ? after[k] : before[k])}` : ""}`);
  }
}

// Lines only one of the texts has, in order.
function lines(before, after) {
  const count = (text) => {
    const m = new Map();
    for (const l of text.split(/\r?\n/)) m.set(l, (m.get(l) ?? 0) + 1);
    return m;
  };
  const [was, now] = [count(before), count(after)];
  const out = [];
  for (const [l, n] of was) if (n > (now.get(l) ?? 0) && l.trim()) out.push(`- ${short(l)}`);
  for (const [l, n] of now) if (n > (was.get(l) ?? 0) && l.trim()) out.push(`+ ${short(l)}`);
  return out.length || before.trimEnd() === after.trimEnd() ? out : ["~ the same lines in another order"];
}

// What changed in the contract file `name` from `before`, its text on disk
// (null when there's none), to `after`, what the probe returned.
export function diff(name, before, after) {
  if (before === null) return ["+ (a new snapshot)"];
  const text = textOf(after);
  if (name.endsWith(".json")) {
    let was, now;
    try {
      now = JSON.parse(text);
    } catch (e) {
      throw new Error(`the probe's ${name} isn't JSON: ${e.message}`);
    }
    try {
      was = JSON.parse(before);
    } catch {
      return ["~ the snapshot on disk isn't JSON"];
    }
    const out = [];
    walk(was, now, "", out);
    return out;
  }
  return lines(before, text);
}
