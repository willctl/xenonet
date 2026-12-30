// What the price probes (integrations/{anthropic,openai,xai,google}-api) share:
// reading a page, and LiteLLM's public table of model prices, which says of
// each model which page of its provider's it was taken from. The probes of the
// providers whose own pages can't be read by a program go by it. It's a
// second reader of those pages, not the provider's word: a rate that moves in
// it says to go and look at the page.
import fs from "node:fs";
import path from "node:path";
import { libraryRoot } from "./xenolib.mjs";

export const LITELLM = "https://raw.githubusercontent.com/BerriAI/litellm/main/model_prices_and_context_window.json";

// curl rather than fetch, which doesn't go through a proxy on its own.
export async function read(run, url) {
  const r = await run("curl", ["-fsSL", "--max-time", "60", "--retry", "2", url]);
  if (r.code !== 0) throw new Error(`couldn't read ${url}: ${r.stderr.trim().slice(0, 300) || `curl exited with ${r.code}`}`);
  return r.stdout;
}

const perMillion = (v) => (typeof v === "number" ? Math.round(v * 1e6 * 1e6) / 1e6 : undefined);

// LiteLLM's names for the rates pricing.json has, as the tests in
// crates/xenolib-model/src/usage/pricing.rs name them.
const RATES = {
  input: "input_cost_per_token",
  output: "output_cost_per_token",
  read: "cache_read_input_token_cost",
  write: "cache_creation_input_token_cost",
};
// OpenAI's priority tier, the only one XenoNet's sessions say they ran in.
const PRIORITY = {
  priority_input: "input_cost_per_token_priority",
  priority_output: "output_cost_per_token_priority",
  priority_read: "cache_read_input_token_cost_priority",
};
const LONG = { long_input: "input", long_output: "output", long_read: "read", long_write: "write" };

function rates(row, { over, priority }) {
  const out = {};
  const put = (name, v) => v !== undefined && (out[name] = v);
  for (const [name, key] of Object.entries({ ...RATES, ...(priority && PRIORITY) })) put(name, perMillion(row[key]));
  if (over) for (const [name, of] of Object.entries(LONG)) put(name, perMillion(row[`${RATES[of]}_above_${over}k_tokens`]));
  return out;
}

// The models pricing.json has of one provider, by the first name of each
// that LiteLLM knows, with LiteLLM's rates for them. A model LiteLLM has
// dropped is in the notes.
export async function litellm(run, provider, { prefix = "", over, priority = false }) {
  const table = JSON.parse(await read(run, LITELLM));
  const ours = JSON.parse(fs.readFileSync(path.join(libraryRoot(), "crates/xenolib-model/src/usage/pricing.json"), "utf8"));
  const prices = {};
  const notes = [];
  for (const m of ours.models.filter((m) => m.provider === provider)) {
    const id = m.ids.find((id) => table[prefix + id]);
    if (id) prices[id] = rates(table[prefix + id], { over, priority });
    else notes.push(`LiteLLM's table no longer has ${m.ids[0]}`);
  }
  return { prices: Object.fromEntries(Object.entries(prices).sort(([a], [b]) => (a < b ? -1 : 1))), notes };
}
