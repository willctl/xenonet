// Actors' tokens (electron/lib/tokens.js; docs/design/actors/interface.md,
// section 2): their shape.
import { test } from "node:test";
import assert from "node:assert/strict";
import { isToken } from "../electron/lib/tokens.js";

test("a token is written as xenonet_actor_ and base64url; only the service says it's one", () => {
  const token = `xenonet_actor_${"Ab-_".repeat(20)}`;
  assert.equal(isToken(token), true);
  for (const bad of [`${token}=`, "xenonet_actor_short", `xenonet_gateway_${"x".repeat(64)}`, `xenonet_actor_${"a".repeat(16385)}`, null, 7]) assert.equal(isToken(bad), false, String(bad));
});
