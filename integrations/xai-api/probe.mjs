// xAI's prices as LiteLLM's table has them, from xAI's own models endpoint.
import { litellm } from "../../scripts/model-prices.mjs";

export async function probe({ run }) {
  const { prices, notes } = await litellm(run, "xai", { prefix: "xai/", over: 200 });
  return { files: { "contract/prices.json": prices }, notes };
}
