// The throwaway mode's marker (crates/xenonet-service/src/throwaway.rs,
// `MARKER`): a program that holds it is xenonet-throwaway, the mode for test
// machines (docs/design/test-identity.md), and never the xenonet that
// XenoNet Dev or the MCP servers run.
import fs from "node:fs";

export const THROWAWAY_MARKER = "xenonet-throwaway-mode-marker";

// Whether the file holds the marker; false when it can't be read.
export function holdsThrowaway(file, read = (f) => fs.readFileSync(f)) {
  try {
    return read(file).includes(Buffer.from(THROWAWAY_MARKER));
  } catch {
    return false;
  }
}
