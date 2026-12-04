// The throwaway mode's feature stays out of every build but its own
// program's (docs/design/test-identity.md): the whitelist rule.
import { test } from "node:test";
import assert from "node:assert/strict";
import { throwawayBreaches } from "../scripts/throwaway-rule.mjs";

const cli = `
[[bin]]
name = "xenonet-throwaway"
required-features = ["throwaway"]

[features]
throwaway = ["xenonet-service/throwaway"]
`;

test("the exact entries that wire the mode are allowed, and nothing else", () => {
  assert.deepEqual(throwawayBreaches("xenonet-cli", cli), []);
  assert.deepEqual(throwawayBreaches("xenonet-service", '[features]\nthrowaway = ["xenonet-http/throwaway"]\n'), []);
  assert.deepEqual(throwawayBreaches("xenonet-http", "[features]\nthrowaway = []\n"), []);
});

test("every other way to turn it on is a breach", () => {
  const breach = (crate, text) => assert.ok(throwawayBreaches(crate, text).length > 0, `${crate}: ${text}`);
  breach("xenonet-cli", '[dependencies]\nxenonet-service = { workspace = true, features = ["throwaway"] }\n');
  breach("xenonet-cli", '[dev-dependencies]\nxenonet-service = { workspace = true, features = ["throwaway"] }\n');
  breach("xenonet-cli", '[build-dependencies]\nx = { features = ["throwaway"] }\n');
  breach("xenonet-cli", '[target.\'cfg(unix)\'.dev-dependencies]\nx = { features = ["throwaway"] }\n');
  breach("xenonet-cli", cli + '\ndefault = ["xenonet-service/throwaway"]\n');
  breach("xenonet-cli", cli + '\ndefault = ["throwaway"]\n');
  breach("xenonet-cli", cli + '\nother = ["throwaway"]\n');
  breach("xenonet-state", '[features]\nthrowaway = []\n');
  breach("xenonet-service", '[features]\nthrowaway = ["xenonet-http/throwaway", "x/throwaway"]\n');
  breach("xenonet-http", '[dependencies]\nxenonet-service.workspace = true\n[features]\nthrowaway = ["x"]\n');
});

test("the keys' testing feature is for dev-dependencies alone", () => {
  assert.deepEqual(throwawayBreaches("xenonet-service", '[dev-dependencies]\nxenonet-keys = { workspace = true, features = ["testing"] }\n'), []);
  assert.ok(throwawayBreaches("xenonet-service", '[dependencies]\nxenonet-keys = { workspace = true, features = ["testing"] }\n').length > 0);
  assert.ok(throwawayBreaches("xenonet-net", '[features]\nx = ["xenonet-keys/testing"]\n').length > 0);
  assert.deepEqual(throwawayBreaches("xenonet-keys", "[features]\ntesting = []\n"), []);
});

test("comments don't count", () => {
  assert.deepEqual(throwawayBreaches("xenonet-state", "# the throwaway mode, not here\n"), []);
});
