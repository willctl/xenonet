// The app has no package to read, and its download wants a Mac: what can be
// checked from anywhere is the name and the bundle id Homebrew has for it.
import { cask } from "../cursor/cask.mjs";

export async function probe({ run }) {
  return { files: { "contract/app.json": await cask(run, "grok-bot") }, notes: [] };
}
