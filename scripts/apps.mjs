// The app registry's data for the Rust (crates/xenonet-adapter/src/apps.json),
// from src/shared/apps.js, which the JS and the page keep: its entries, as they
// are, in order, each with the version of the app its integration's record says
// XenoNet was verified with (`checked`, integrations/<id>/integration.json),
// which the doctor compares with the one installed.
//
//   node scripts/apps.mjs           writes crates/xenonet-adapter/src/apps.json
//   node scripts/apps.mjs --check   fails if it's out of date
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { APPS } from "../src/shared/apps.js";
import { integrationOf, readRecords } from "./integrations/records.mjs";

// The apps with their verified versions. An app with no record keeps what
// its entry says. Only a version as app/v1 has it: x.y.z first.
export function withVersions(apps, records) {
  const verified = new Map(records.map(({ id, record }) => [id, record?.upstream?.[0]?.verified]));
  return apps.map((app) => {
    if (!verified.has(integrationOf(app))) return app;
    const version = verified.get(integrationOf(app));
    if (/^\d+\.\d+\.\d+/.test(version ?? "")) return { ...app, checked: version };
    const { checked: _, ...rest } = app;
    return rest;
  });
}

function main() {
  const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
  const json = `${JSON.stringify(withVersions(APPS, readRecords(root)), null, 1)}\n`;
  const file = path.join(root, "crates/xenonet-adapter/src/apps.json");
  if (process.argv.includes("--check")) {
    if (!fs.existsSync(file) || fs.readFileSync(file, "utf8") !== json) {
      console.error("crates/xenonet-adapter/src/apps.json is out of date with src/shared/apps.js and integrations/: node scripts/apps.mjs");
      process.exit(1);
    }
  } else {
    fs.writeFileSync(file, json);
    console.log(`wrote crates/xenonet-adapter/src/apps.json (${APPS.length} apps)`);
  }
}

if (process.argv[1] && fs.realpathSync(process.argv[1]) === fileURLToPath(import.meta.url)) main();
