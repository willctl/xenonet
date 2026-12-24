# xeno scripts (prototype)

A script gives work to coding agents and combines what they answer, in plain TypeScript that Node 22.24
or later runs directly. Every call is journaled, so a run that stops goes on from where it was without paying
again. Types are only stripped: no `enum`, `namespace` or parameter properties.

```ts
import { type Context, type Meta, t } from "../index.ts";

export const meta: Meta = {
  name: "two-opinions",
  grant: { harnesses: ["claude-code"], tokens: 40_000, minutes: 5, acts: ["read_files"] },
};

const opinion = t.object({ risky: t.boolean(), why: t.string("one sentence") });

export default async function (x: Context, input: { dir: string; file: string }) {
  const text = (await x.act("read_files", { dir: input.dir, files: [input.file] }))[input.file];
  const models = ["claude-haiku-5-5", "claude-sonnet-5-6"];
  const said = await x.all(models, (model) =>
    x.open("claude-code", { model }).ask(`Is this risky to run?\n${text}`, { returns: opinion }));
  return { risky: said.some((o) => o.risky), why: said.map((o) => o.why) };
}
```

`meta.grant` is all the run may use: harnesses (`claude-code`, `codex`), tokens, minutes, acts, and
`edits: true` if a session may change files. Going past it throws.

## Calls

`x.open(harness, { model?, cwd?, instructions?, grant? })` returns a session, at once. Sessions differ in
what they can reach:

- without `cwd`: no files, so put what it needs in the prompt;
- with `cwd`: reads files in that folder;
- with `cwd` and `grant: { edits: true }`: edits them too. The run's grant needs `edits: true`.

No session can run a command. Run it with `x.act("exec", …)` and put the output in the next prompt.

`await session.ask(prompt, { returns?, reserve?, timeout? })` returns text, or with `returns` a checked,
typed value. Asks in one session are one conversation; open another session for a fresh one. `reserve` is
the tokens set aside before the turn (default 5000). `timeout` is in seconds (default 600).

`await x.act(name, input, { key? })` does something outside the script, and is recorded. The acts:

- `exec` `{ cwd, command: ["node", "--test"] }` → `{ code, output }`. No shell; a non-zero code doesn't throw.
- `write_files` `{ dir?, files: { "a.txt": "text" } }` → `{ dir }`, a new temp folder if you give none.
- `read_files` `{ dir, files: ["a.txt"] }` → `{ "a.txt": "text" }`.

Give a `key` when doing the act twice is harmless. An act without one that is cut off stops the run for a
person to look at.

`await x.all(items, (item, i) => …)` runs a branch per item and gives the results in order. Use it rather
than `Promise.all(items.map(…))`: each branch gets its own place in the journal. A branch that may fail
should catch its own error.

`await x.wait(event, { timeout?, returns? })` waits (seconds) for `xeno.ts send <run> <event> [json]`, and returns
its value.

`x.narrow({ tokens?, minutes?, acts?, harnesses?, edits? })` returns a context like `x` with less. Its tokens are
set aside from the parent's; `child.close()` gives back what it didn't spend.

`x.now()` and `x.random()` stand in for `Date.now()` and `Math.random()`, which would differ on a resume.

## Schemas

`t.string(about?)`, `t.number(about?)`, `t.boolean(about?)`, `t.enum(["a", "b"], about?)`, `t.array(item, about?)`,
`t.object({ … }, about?)`, `t.optional(schema)`. The model reads `about`. `Infer<typeof schema>` is the type.

## Errors

All are exported classes: `OverBudget`, `Denied`, `ActFailed`, `WaitTimeout`, and `HarnessFailure` with a `kind`
(`signed_out`, `rate_limited`, `timed_out`, `not_installed`, `bad_output`, `crashed`). `Diverged` and
`Ambiguous` can't be caught: they end the run.

## Rules

- Reach the outside only through `x`, so that a resume sees the same world. No `fs`, `fetch`, `Date.now()`.
  This is a convention: a script runs with all of your rights, so read one before you run it.
- Bound every loop.
- Return a value that JSON can hold.

## Running

```sh
node sdk/xeno.ts run <script> [--input json] [--run id]   # the same id goes on with that run
node sdk/xeno.ts run <script> --fake                      # a dry run: no model, sample answers
node sdk/xeno.ts show <run>
node sdk/xeno.ts send <run> <event> [json]
node --test "sdk/test/*.test.ts"
```

A resume needs the same script and input; a changed script needs a new run.
