// The relay settings XenoNet gives people (docs/guide/own-relay.md) and the
// lab (scripts/lab/guest.sh), held against what the pinned iroh-relay takes
// (integrations/iroh-relay/contract, read from its crate). iroh-relay passes
// over a key it doesn't know, so a renamed one would go unnoticed.
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";

const read = (f) => readFileSync(new URL(`../${f}`, import.meta.url), "utf8");
const contract = JSON.parse(read("integrations/iroh-relay/contract/relay.json"));

// The keys a TOML text sets, by table ("" for the top).
function keysOf(toml) {
  const out = [];
  let table = "";
  for (const line of toml.split("\n")) {
    table = /^\[(\w+)\]$/.exec(line)?.[1] ?? table;
    const key = /^(\w+) = /.exec(line)?.[1];
    if (key) out.push([table, key]);
  }
  return out;
}

test("every relay setting in the guide and the lab is one iroh-relay takes", () => {
  const guide = [...read("docs/guide/own-relay.md").matchAll(/```toml\n([\s\S]*?)```/g)].map((m) => m[1]);
  const lab = /\nenable_relay = true\nhttp_bind_addr[\s\S]*?\nEOF/.exec(read("scripts/lab/guest.sh"))?.[0];
  assert.ok(guide.length >= 2 && lab, "the settings are where this test looks");
  for (const toml of [...guide, lab]) {
    for (const [table, key] of keysOf(toml)) {
      const known = table === "tls" ? contract.tls : contract.config;
      assert.ok(known.includes(key), `iroh-relay has no ${table ? `${table}.` : ""}${key}`);
    }
    const mode = /cert_mode = "(\w+)"/.exec(toml)?.[1];
    if (mode) assert.ok(contract.certModes.includes(mode), mode);
  }
});
