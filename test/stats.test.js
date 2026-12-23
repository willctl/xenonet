// How numbers read (src/shared/units.js).
import { test } from "node:test";
import assert from "node:assert/strict";
import { money, tokens, duration, share } from "../src/shared/units.js";

test("units: money, tokens, durations and shares as people read them", () => {
  assert.deepEqual([money(1234.5), money(0.004), money(0), money(null)], ["$1,234.50", "<$0.01", "$0.00", "no price"]);
  assert.deepEqual([tokens(313157871), tokens(200000), tokens(14600), tokens(840)], ["313.2M", "200k", "14.6k", "840"]);
  assert.deepEqual([duration(20000), duration(52 * 60e3), duration(68 * 60e3), duration(120 * 60e3)], ["20 s", "52 min", "1 h 8 min", "2 h"]);
  assert.deepEqual([share(1, 3), share(1, 1000), share(0, 5), share(1, 0)], ["33%", "<1%", "0%", ""]);
});
