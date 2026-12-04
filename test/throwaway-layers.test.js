// The throwaway mode's feature stays out of every build but its own
// program's (docs/design/test-identity.md): the whitelist rule, on cargo
// metadata's parsed data.
import { test } from "node:test";
import assert from "node:assert/strict";
import { throwawayBreaches, configBreaches } from "../scripts/throwaway-rule.mjs";

const pkg = (name, extra = {}) => ({ name, features: {}, dependencies: [], targets: [], ...extra });
const dep = (name, features = [], kind = null) => ({ name, kind, features });
const wired = () => [
  pkg("xenonet-http", { features: { throwaway: [] } }),
  pkg("xenonet-service", { features: { throwaway: ["xenonet-http/throwaway"] } }),
  pkg("xenonet-cli", { features: { throwaway: ["xenonet-service/throwaway"] }, targets: [{ name: "xenonet-throwaway", "required-features": ["throwaway"] }, { name: "xenonet" }] }),
  pkg("xenonet-keys", { features: { testing: [] } }),
];
const breaches = (packages) => throwawayBreaches({ packages });
const withExtra = (name, extra) => [...wired(), pkg(name, extra)];

test("the exact wiring is allowed", () => {
  assert.deepEqual(breaches(wired()), []);
  const service = wired().map((p) => (p.name === "xenonet-service" ? { ...p, dependencies: [dep("xenonet-keys", ["testing"], "dev")] } : p));
  assert.deepEqual(breaches(service), [], "the keys' testing feature in a dev-dependency");
});

test("every other way to turn it on is a breach, whatever the manifest's spelling", () => {
  const bad = (packages, why) => assert.ok(breaches(packages).length > 0, why);
  for (const kind of [null, "dev", "build"]) bad(withExtra("xenonet-state", { dependencies: [dep("xenonet-service", ["throwaway"], kind)] }), `a ${kind} dependency's features`);
  bad(withExtra("xenonet-state", { features: { default: ["xenonet-service/throwaway"] } }), "a default that reaches it");
  bad(withExtra("xenonet-state", { features: { default: ["throwaway"] } }), "a default naming it");
  bad(withExtra("xenonet-state", { features: { other: ["xenonet-service?/throwaway"] } }), "a weak forward");
  bad(withExtra("xenonet-state", { features: { throwaway: [] } }), "a crate that isn't one of the three defines it");
  bad(wired().map((p) => (p.name === "xenonet-cli" ? { ...p, features: { throwaway: ["xenonet-service/throwaway"], default: ["throwaway"] } } : p)), "the cli's own default");
  bad(wired().map((p) => (p.name === "xenonet-service" ? { ...p, features: { throwaway: ["xenonet-http/throwaway", "x/throwaway"] } } : p)), "extra values");
  bad(wired().map((p) => (p.name === "xenonet-http" ? { ...p, features: { throwaway: ["x"] } } : p)), "other values");
  bad(withExtra("xenonet-state", { targets: [{ name: "tool", "required-features": ["throwaway"] }] }), "another target requiring it");
});

test("the keys' testing feature is for dev-dependencies alone, in any table form", () => {
  for (const kind of [null, "build"]) assert.ok(breaches(withExtra("xenonet-net", { dependencies: [dep("xenonet-keys", ["testing"], kind)] })).length > 0, `${kind}`);
  assert.ok(breaches(withExtra("xenonet-net", { features: { x: ["xenonet-keys/testing"] } })).length > 0);
});

test("a committed cargo config that names it is a breach", () => {
  assert.deepEqual(configBreaches([{ path: ".cargo/config.toml", text: "[build]\nrustflags = [\"-C\", \"opt-level=1\"]\n" }]), []);
  assert.equal(configBreaches([{ path: ".cargo/config.toml", text: 'rustflags = ["--cfg", "feature=\\"throwaway\\""]' }]).length, 1);
});
