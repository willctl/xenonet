// After the throwaway feature has been built (npm run lint:rust): the
// xenonet program, which XenoNet Dev runs, holds none of the throwaway mode,
// and xenonet-throwaway holds it. Fails when a feature build has rewritten
// target/*/xenonet with the mode in it, or built the other without it.
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { THROWAWAY_MARKER } from "./rust-release.mjs";

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const exe = process.platform === "win32" ? ".exe" : "";
let bad = 0;
for (const profile of ["debug", "release"]) {
  const plain = path.join(root, "target", profile, `xenonet${exe}`);
  const mode = path.join(root, "target", profile, `xenonet-throwaway${exe}`);
  if (fs.existsSync(plain) && fs.readFileSync(plain).includes(Buffer.from(THROWAWAY_MARKER))) {
    console.error(`${path.relative(root, plain)} holds the throwaway mode: a build with the feature rewrote it (build the program with --bin xenonet-throwaway)`);
    bad++;
  }
  if (fs.existsSync(mode) && !fs.readFileSync(mode).includes(Buffer.from(THROWAWAY_MARKER))) {
    console.error(`${path.relative(root, mode)} lacks the throwaway mode's marker`);
    bad++;
  }
}
if (!bad) console.log("xenonet holds no throwaway mode, and xenonet-throwaway holds it.");
process.exitCode = bad ? 1 : 0;
