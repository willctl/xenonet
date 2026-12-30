// Resolve the exact source Cargo uses. No sibling checkout or moving branch.
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import { cargoCommand } from "./cargo.mjs";

const root = fileURLToPath(new URL("../", import.meta.url));
let cached;
export function libraryRoot() {
  if (cached) return cached;
  const [bin, args, env] = cargoCommand(["metadata", "--format-version", "1", "--locked"]);
  const metadata = JSON.parse(execFileSync(bin, args, { cwd: root, env, windowsHide: true, maxBuffer: 128 << 20 }));
  const libs = metadata.packages.filter((p) => p.name.startsWith("xenolib-"));
  const model = libs.find((p) => p.name === "xenolib-model");
  assert.match(model.source, /^git\+https:\/\/github\.com\/willctl\/xenolib\.git\?rev=([a-f0-9]{40})#\1$/);
  assert.ok(libs.every((p) => p.source === model.source), "Use one XenoLib revision");
  const fuzz = fs.readFileSync(path.join(root, "fuzz/Cargo.lock"), "utf8");
  for (const block of fuzz.split("[[package]]")) {
    if (block.includes('name = "xenolib-')) assert.ok(block.includes(`source = "${model.source}"`), "Update the fuzz workspace to the same XenoLib revision");
  }
  cached = path.resolve(path.dirname(model.manifest_path), "../..");
  return cached;
}

if (process.argv[1] && pathToFileURL(process.argv[1]).href === import.meta.url) {
  const lib = libraryRoot();
  // The JS docs check covers local files. Resolve cross-repo links here,
  // where Cargo has materialized the same revision as the workspace.
  const docs = fs.readdirSync(path.join(root, "docs"), { recursive: true })
    .filter((p) => p.endsWith(".md")).map((p) => path.join("docs", p));
  for (const doc of ["README.md", "SECURITY.md", ".oss-scanner/threat_model.md", ...docs]) {
    const text = fs.readFileSync(path.join(root, doc), "utf8");
    for (const [, file] of text.matchAll(/github\.com\/willctl\/xenolib\/(?:blob|tree)\/main\/(crates\/[\w./-]+)/g)) {
      assert.ok(fs.existsSync(path.join(lib, file)), `${doc} names a missing XenoLib file: ${file}`);
    }
  }
  const json = (base, f) => JSON.parse(fs.readFileSync(path.join(base, f), "utf8"));
  const schemas = (base) => fs.readdirSync(path.join(base, "schemas"), { recursive: true })
    .filter((p) => p.endsWith(".json") && !p.startsWith("vendor" + path.sep)).sort();
  assert.deepEqual(schemas(root), schemas(lib), "Schema list differs from XenoLib");
  const files = schemas(lib).map((p) => path.join("schemas", p));
  for (const f of files) assert.deepEqual(json(root, f), json(lib, f), `${f} differs from the pinned XenoLib checkout`);
  console.log(`${files.length} packaged schemas agree with XenoLib.`);
}
