// The guide's table of what XenoNet supports, written from the records, so
// a person reads one page and nobody keeps a second copy of the versions by
// hand. `npm run integrations -- table` writes it, `probe --write` and `bump`
// keep it, and `check` fails when it isn't current.
import { isRevision } from "./versions.mjs";

export const TABLE_IN = "docs/guide/integration-upkeep.md";
const BEGIN = "<!-- supported: written by npm run integrations -- table -->";
const END = "<!-- /supported -->";

const HOW = { live: "run", package: "package read", docs: "docs read", recorded: "real sample" };
// Upstreams named in a row. A record of many (the crates) says how many more.
const NAMED = 4;

const cell = (text) => text.replace(/\|/g, "\\|").replace(/</g, "&lt;").replace(/\s+/g, " ").trim();
const short = (version) => (isRevision(version) ? version.slice(0, 7) : version);

// The versions, the main upstream first.
function verified({ upstream }) {
  const named = upstream.slice(0, upstream.length > NAMED ? 1 : NAMED).map((u) => `${u.name.replace(/^https:\/\/(github\.com\/)?/, "")} ${u.verified ? short(u.verified) : "(none)"}`);
  return `${named.join(", ")}${upstream.length > named.length ? `, and ${upstream.length - named.length} more` : ""}`;
}

// How its surfaces were checked, each way once, with the version where that
// isn't one of the row's.
function how({ upstream, surfaces }) {
  const row = new Set(upstream.map((u) => u.verified));
  const ways = surfaces.map((s) => `${HOW[s.how]}${s.verified && !row.has(s.verified) ? ` (${short(s.verified)})` : ""}`);
  return Object.values(HOW)
    .flatMap((way) => [...new Set(ways)].filter((w) => w === way || w.startsWith(`${way} (`)))
    .join(", ");
}

// What an entry of `unverified` is about: its first clause, without what's
// in parentheses. How to check it is in the record.
const about = (text) => /^(.+?)(?:[:;](?=\s)|(?<!\.)\.(?=\s|$)|$)/s.exec(text.replace(/\s*\([^()]*\)/g, ""))[1];

export function supported(records) {
  const rows = records.map(({ id, record }) => `| [${id}](../../integrations/${id}/integration.json) | ${record.kind} | ${cell(verified(record))} | ${cell(how(record))} | ${cell(record.unverified.map(about).join("; ")) || "-"} |`);
  return ["| Integration | Kind | Verified | How | Unverified |", "|---|---|---|---|---|", ...rows].join("\n");
}

// The guide with the table in its place.
export function place(text, table) {
  const [from, to] = [text.indexOf(BEGIN), text.indexOf(END)];
  if (from < 0 || to < from) throw new Error(`${TABLE_IN} has no place for the table: ${BEGIN} and ${END}`);
  return `${text.slice(0, from + BEGIN.length)}\n\n${table}\n\n${text.slice(to)}`;
}
