// OpenAI's prices as LiteLLM's table has them (its own pages refuse
// programs), and the models Codex offers, from the list it's built with.
import { litellm, read } from "../../scripts/model-prices.mjs";

export async function probe({ versions, run }) {
  const { prices, notes } = await litellm(run, "openai", { over: 272, priority: true });
  const at = versions["@openai/codex"];
  const list = JSON.parse(await read(run, `https://raw.githubusercontent.com/openai/codex/rust-v${at}/codex-rs/models-manager/models.json`));
  const offered = list.models.filter((m) => m.visibility === "list").map((m) => m.slug);
  return { files: { "contract/prices.json": prices, "contract/codex-models.json": offered.sort() }, notes };
}
