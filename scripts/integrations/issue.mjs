// The one issue the weekly workflow keeps up to date with what moved. The
// report it's written from was made by a job that ran freshly downloaded
// programs, so nothing in it is taken for more than text: what they could
// have written goes inside a code block, cut to a size, and GitHub turns
// no name in one into a mention.
import { createHash } from "node:crypto";

const MARK = "<!-- integration-upkeep";
export const TITLE = "Integrations: what moved upstream";
const BODY_MAX = 60_000;
const STALE_DAYS = 60;

const text = (v, max = 300) =>
  String(v ?? "")
    .replace(/[\u0000-\u0008\u000b-\u001f\u007f-\u009f\u200b-\u200f\u2028-\u202e\u2066-\u2069]/g, " ")
    .slice(0, max);
const line = (v, max) => text(v, max).replace(/\s+/g, " ").trim();
// Inside a table's code span: neither its end nor the cell's.
const code = (v) => `\`${line(v, 120).replace(/[`|]/g, "'") || "-"}\``;
function block(body) {
  const fence = "`".repeat(Math.max(3, ...[...body.matchAll(/`+/g)].map((m) => m[0].length + 1)));
  return `${fence}text\n${body}\n${fence}`;
}
const list = (v) => (Array.isArray(v) ? v : []);

// { moved, body, print } of a report ({ upstreams, probes }): whether
// anything needs a person, the issue's text, and what tells one state from
// another whatever day it is.
export function render(report, today = new Date().toISOString().slice(0, 10)) {
  const rows = list(report.upstreams);
  const probes = list(report.probes);
  const behind = rows.filter((r) => r.state === "behind");
  const held = rows.filter((r) => r.state === "held");
  const young = rows.filter((r) => r.state === "young");
  const lost = rows.filter((r) => r.error);
  const differ = probes.filter((p) => list(p.files).some((f) => list(f.changes).length));
  const failed = probes.filter((p) => p.error);
  const pages = rows.filter((r) => r.registry === "manual" && (Date.parse(today) - Date.parse(r.checked ?? 0)) / 86_400_000 > STALE_DAYS);

  const parts = [];
  if (behind.length) parts.push("## Newer versions", ["| Integration | Upstream | Verified | Newest |", "|---|---|---|---|", ...behind.map((r) => `| ${code(r.id)} | ${code(r.name)} | ${code(r.verified)} | ${code(r.latest)} |`)].join("\n"));
  if (differ.length) {
    parts.push("## What XenoNet depends on that changed", "Read from the newest versions, against the snapshots in `integrations/<id>/contract/`.");
    for (const p of differ) {
      const lines = [];
      for (const f of p.files.filter((x) => list(x.changes).length)) {
        const surfaces = list(f.surfaces);
        lines.push(`${line(f.file)}${surfaces.length ? ` (${surfaces.map((s) => line(s.name)).join(", ")})` : ""}`);
        for (const c of f.changes.slice(0, 40)) lines.push(`  ${line(c)}`);
        if (f.changes.length > 40) lines.push(`  and ${f.changes.length - 40} more`);
        lines.push(`  code that uses it: ${[...new Set(surfaces.flatMap((s) => list(s.used)))].map((u) => line(u)).join(", ") || "not recorded"}`);
      }
      parts.push(`### ${code(p.id)}`, block(lines.join("\n")));
    }
  }
  if (failed.length) parts.push("## Probes that failed", block(failed.map((p) => `${line(p.id)}: ${line(p.error, 600)}`).join("\n")));
  if (lost.length) parts.push("## Versions that couldn't be asked", block(lost.map((r) => `${line(r.id)} (${line(r.name)}): ${line(r.error)}`).join("\n")));
  const moved = parts.length > 0;
  const print = createHash("sha256").update(parts.join("\n")).digest("hex").slice(0, 16);
  if (young.length) parts.push("## Too new to take yet", block(young.map((r) => `${line(r.id)} (${line(r.name)}) at ${line(r.verified)}: ${line(r.latest)} came out ${line(r.published, 10)}`).join("\n")));
  if (held.length) parts.push("## Held back on purpose", block(held.map((r) => `${line(r.id)} (${line(r.name)}) at ${line(r.verified)}, with ${line(r.latest)} out: ${line(r.held)}`).join("\n")));
  if (pages.length) parts.push(`## No feed: pages nobody has read in ${STALE_DAYS} days`, block(pages.map((r) => `${line(r.id)} (${line(r.name)}), last ${line(r.checked) || "never"}: ${line(r.page)}`).join("\n")));

  const head = moved
    ? "To take a new version: `npm run integrations -- bump <id>`, run the tests it names, fix what fails, and commit the record, its snapshots and the fix together. [docs/guide/integration-upkeep.md](../blob/main/docs/guide/integration-upkeep.md) says more. The weekly Integrations workflow rewrites this issue, and closes it when nothing is left."
    : "There's no newer version to take, and what XenoNet depends on is as the snapshots have it.";
  let body = [`${MARK} ${print} -->`, head, `Last looked: ${today}.`, ...parts].join("\n\n");
  // Cut between lines, and close the block the cut may have opened.
  if (body.length > BODY_MAX) {
    body = body.slice(0, body.lastIndexOf("\n", BODY_MAX));
    const open = body.split("\n").reduce((fence, l) => (fence ? (l === fence ? null : fence) : (/^(`{3,})text$/.exec(l)?.[1] ?? null)), null);
    body += `${open ? `\n${open}` : ""}\n\nThe rest is in the workflow's report.`;
  }
  return { moved, body, print };
}

// Writes it: the one issue this workflow opened, made when there's none,
// opened again when something new moved, closed when nothing has. `api(method,
// path, body)` asks GitHub about the repository.
export async function keep(report, api, today) {
  const { moved, body, print } = render(report, today);
  const found = await api("GET", "/issues?state=all&creator=github-actions%5Bbot%5D&sort=created&direction=desc&per_page=100");
  const issue = found.find((i) => !i.pull_request && i.user?.login === "github-actions[bot]" && i.body?.startsWith(MARK));
  if (!issue) {
    if (!moved) return "nothing has moved, so there's no issue to open";
    const made = await api("POST", "/issues", { title: TITLE, body });
    return `opened #${made.number}`;
  }
  // Closed by a person who has seen all of this: left closed.
  const seen = issue.state === "closed" && issue.body.startsWith(`${MARK} ${print} `);
  const state = moved && !seen ? "open" : "closed";
  await api("PATCH", `/issues/${issue.number}`, { title: TITLE, body, state });
  return `#${issue.number} is up to date and ${state}`;
}
