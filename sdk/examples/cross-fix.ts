import { type Context, type Meta, t } from "../index.ts";

export const meta: Meta = {
  name: "cross-fix",
  grant: { harnesses: ["claude-code"], tokens: 150_000, minutes: 10, acts: ["write_files", "read_files", "exec"], edits: true },
};

// A made-up project. The second fault (a range that ends before it starts) has no test, so only a
// reader finds it.
const project = {
  "package.json": '{ "type": "module" }\n',
  "ranges.js": `/** Merges overlapping or touching [start, end] ranges, sorted by start. A range given backwards
 * ([5, 1]) means the same as [1, 5]. Never changes its argument. */
export function merge(ranges) {
  const out = [];
  for (const [start, end] of ranges.sort()) {
    const last = out[out.length - 1];
    if (last && start < last[1]) last[1] = end;
    else out.push([start, end]);
  }
  return out;
}
`,
  "ranges.test.js": `import assert from "node:assert/strict";
import { test } from "node:test";
import { merge } from "./ranges.js";
test("overlapping", () => assert.deepEqual(merge([[1, 4], [2, 6]]), [[1, 6]]));
test("touching", () => assert.deepEqual(merge([[1, 2], [2, 3]]), [[1, 3]]));
test("inside", () => assert.deepEqual(merge([[1, 9], [2, 3]]), [[1, 9]]));
test("numbers, not strings", () => assert.deepEqual(merge([[10, 11], [9, 9]]), [[9, 9], [10, 11]]));
`,
};

const review = t.object({
  approved: t.boolean("true only if you would merge it as it is"),
  problems: t.array(t.string("one fault, with an input that shows it")),
});

export default async function (x: Context) {
  const { dir } = await x.act("write_files", { files: project });
  const coder = x.open("claude-code", { model: "claude-haiku-5-5", cwd: dir, grant: { edits: true }, instructions: "You fix code in this folder. Change as little as you need to. You can't run anything; the tests are run for you." });
  const critic = x.open("claude-code", { model: "claude-sonnet-5-6", cwd: dir, instructions: "You review code in this folder against its own comments. Report only real faults, never style." });

  const runTests = () => x.act<{ code: number; output: string }>("exec", { cwd: dir, command: ["node", "--test"] });
  let tests = await runTests();
  let problems: string[] = [];
  for (let round = 1; round <= 3; round++) {
    await coder.ask(tests.code ? `The tests fail:\n${tests.output}\nFix ranges.js.` : `A reviewer found these problems in ranges.js. Fix them:\n- ${problems.join("\n- ")}`);
    tests = await runTests();
    if (tests.code) continue;
    const said = await critic.ask("Review ranges.js as it is now.", { returns: review });
    if (said.approved) return { fixed: true, rounds: round, dir };
    problems = said.problems;
  }
  return { fixed: false, problems, tests: tests.code, dir };
}
