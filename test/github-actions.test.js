// The workflows against the actions they use (integrations/github-actions):
// each is pinned to the commit its release's tag names, with that version
// beside it, and given only inputs it takes.
import { test } from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import { load } from "js-yaml";

const flows = new URL("../.github/workflows/", import.meta.url);
const known = JSON.parse(fs.readFileSync(new URL("../integrations/github-actions/contract/actions.json", import.meta.url), "utf8"));
const nameOf = (uses) => /^[\w.-]+\/[\w.-]+/.exec(uses)[0];

// Xenolith's workflows are its own, moved with Xenolith.
for (const file of fs.readdirSync(flows).filter((f) => f.endsWith(".yml") && !f.startsWith("xenolith"))) {
  test(`${file} pins each action to its release's commit and gives it inputs it takes`, () => {
    const text = fs.readFileSync(new URL(file, flows), "utf8");
    for (const [, uses, commit, version] of text.matchAll(/uses: ([\w.-]+\/[^\s@]+)@(\S+)(?: # v(\S+))?/g)) {
      const action = known[nameOf(uses)];
      assert.ok(action, `${uses} has no record in integrations/github-actions`);
      assert.deepEqual([commit, version], [action.commit, action.version], uses);
    }
    for (const step of Object.values(load(text).jobs).flatMap((j) => j.steps ?? [])) {
      // cache/restore is an action of its own, with inputs of its own.
      if (!/^[\w.-]+\/[\w.-]+@/.test(step.uses ?? "")) continue;
      for (const input of Object.keys(step.with ?? {})) assert.ok(known[nameOf(step.uses)].inputs.includes(input), `${step.uses} takes no ${input}`);
    }
  });
}
