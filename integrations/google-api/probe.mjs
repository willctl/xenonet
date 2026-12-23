// Google's prices for the Gemini API as LiteLLM's table has them.
import { litellm } from "../../scripts/model-prices.mjs";

export async function probe({ run }) {
  const { prices, notes } = await litellm(run, "google", { prefix: "gemini/", over: 200 });
  return { files: { "contract/prices.json": prices }, notes };
}
