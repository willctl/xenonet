// Reads Anthropic's published pricing page (its Markdown, which needs no
// account) into the rates XenoNet prices calls with.
import { read } from "../../scripts/model-prices.mjs";

const PAGE = "https://platform.claude.com/docs/en/about-claude/pricing.md";

const table = (text, first) => {
  const lines = text.split("\n");
  const at = lines.findIndex((l) => l.startsWith("|") && first.every((w) => l.includes(w)));
  if (at < 0) throw new Error(`the pricing page has no table with ${first.join(", ")}`);
  const rows = [];
  for (const l of lines.slice(at + 2)) {
    if (!l.startsWith("|")) break;
    rows.push(l.split("|").slice(1, -1).map((c) => c.trim()));
  }
  return rows;
};
const dollars = (cell) => {
  const m = /\$([\d.]+)/.exec(cell);
  if (!m) throw new Error(`not a price: ${cell}`);
  return Number(m[1]);
};
// "Claude Opus 4.1 ([retired…])" is claude-opus-4-1.
const idOf = (name) => name.replace(/\s*\(.*$/, "").replace(/<sup>.*$/, "").trim().toLowerCase().replaceAll(/[ .]/g, "-");

export function prices(page) {
  const out = {};
  for (const [name, input, write5m, write1h, hit, output] of table(page, ["Base input", "5m cache", "1h cache", "Output"])) {
    const r = { input, output, read: hit, write5m, write1h };
    for (const k in r) r[k] = dollars(r[k]);
    const over = /over ([\d,]+) tokens/.exec(name);
    const id = idOf(name);
    if (!over) out[id] = { ...out[id], ...r };
    else out[id] = { ...out[id], long_over: Number(over[1].replaceAll(",", "")), ...Object.fromEntries(Object.entries(r).map(([k, v]) => [`long_${k}`, v])) };
  }
  const fast = page.slice(page.indexOf("### Fast mode pricing"));
  for (const [name, input, output] of table(fast, ["Model", "Input", "Output"])) Object.assign((out[idOf(name)] ??= {}), { fast_input: dollars(input), fast_output: dollars(output) });
  return Object.fromEntries(Object.entries(out).sort(([a], [b]) => (a < b ? -1 : 1)));
}

export async function probe({ run }) {
  return { files: { "contract/prices.json": prices(await read(run, PAGE)) }, notes: [] };
}
