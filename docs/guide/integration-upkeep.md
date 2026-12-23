# Keeping the integrations correct

XenoNet depends on things that change every week: harnesses, provider APIs, desktop apps, protocols, tools and libraries. Each one it integrates with has a folder, `integrations/<id>/`, that says which version XenoNet was verified with, which parts of it XenoNet depends on, and which files here use each part. One command reads them all.

```bash
npm run integrations -- list              # each one, the version verified and the newest
npm run integrations -- outdated          # what has a newer version
npm run integrations -- probe codex       # hold the real thing against the snapshots
npm run integrations -- bump codex        # take the newest version: probe it and record it
npm run integrations -- check             # offline: records, paths, snapshots and pins agree
```

`check` runs in `npm test`. `outdated` asks npm, PyPI, crates.io and GitHub, with no key, and says so when it can't reach one.

## Taking a new version

1. `npm run integrations -- bump <id>` installs the newest version in a temporary folder, reads what XenoNet depends on from it, prints what changed with the files that use it, and writes the new snapshots and version.
2. Run the tests it names. The tests in the adapter hold XenoNet's parsers and settings against the snapshots, so a change that matters fails one by name.
3. Fix what fails, and move the pin if it names one (`Cargo.toml`, `package.json` or `rust-toolchain.toml`).
4. Commit the record, its snapshots and the fix together.

### A version waits three days

When somebody takes over a package and publishes a bad version, it is mostly found and pulled within the first days. So a version counts as the newest only once it has been out for three days. `outdated` names a younger one as too new to take, not as behind, and `bump` takes the newest that is old enough, or nothing. Naming a version for `bump` doesn't get past this.

To take one sooner, such as a fix for a security hole, look at it first, then pass `--min-age 0` (or any number of days). `list`, `outdated`, `probe` and `bump` take it.

The day comes from the registry. A plain git tag or a branch has only the day its author wrote, so `bump` doesn't take one of those by itself: look at it, then name the version. GitHub's releases have a day, when GitHub answers. The wait covers the versions the records follow, not what those install in turn, nor what `cargo update` or `npm update` brings.

### Looking without writing

To look first and write nothing, use `probe <id> --version latest`. Without `--version`, a probe runs at the version already verified, so any difference means the snapshot or the probe is wrong, not the vendor.

An integration with no probe can't be read without signing in, or has no package. Check it as its record's `unverified` says, then record that you did: `npm run integrations -- bump <id> <version> --by-hand`.

If the newest version breaks something you won't fix now, put the reason in the upstream's `held`. It then shows as held, not behind.

## Every week

The Integrations workflow (`.github/workflows/integrations.yml`) runs `outdated` and every probe at the newest versions on Mondays, and whenever you start it by hand. It keeps one issue, "Integrations: what moved upstream": versions out for three days or more, what changed in the parts XenoNet depends on, and the code that uses them. It closes the issue when nothing is left, and leaves it closed if you closed it and nothing new has moved. It never changes code or opens a pull request. The job that runs downloaded programs can only read the repository, and a separate job writes the issue.

## What the doctor says

The version in a harness's record is the one the doctor compares with what's installed: "XenoNet's reader was last checked against Codex 0.180.0; 0.181.0 is installed". `node scripts/apps.mjs` copies it into `crates/xenonet-adapter/src/apps.json`, and `probe --write` and `bump` run that for you. A harness gets the row by naming its command in its adapter (`Platform::command`, and a `check::Release` among its `checks`). Gemini CLI has none: its `--version` takes seconds and leaves a temporary file in `~/.gemini` each time.

## A record

`integrations/<id>/integration.json` is an `integration/v1` (`crates/xenonet-model/src/integration.rs`):

| Field | What |
|---|---|
| `kind` | `harness`, `desktop`, `provider`, `protocol`, `tool` or `library` |
| `owner` | The files and folders here that own what is particular to it. Every adapter must be in one |
| `upstream` | What to follow for new versions, the main one first: `name`, `registry` (`npm`, `pypi`, `crates`, `github`, `git`, or `manual` with the `page` a person reads), `channel` (`latest`, an npm dist-tag, a git branch, or a line such as `5.x`), `verified` and the day it was `checked`. `repo` is the GitHub repository when the name isn't it |
| `surfaces` | The parts XenoNet depends on: the files that use each (`used`), `how` it was checked (`live`, `package`, `docs` or `recorded`), its `snapshot`, and the version it was `verified` at |
| `minimum` | The oldest version XenoNet supports, or null |
| `unverified` | What couldn't be checked, and how to check it. Never leave a guess out of this list |

A dependency's `verified` must be the version its lockfile has. An app in `src/shared/apps.js` that XenoNet does more than name has a record too, under its product's name (`openai/codex` is `integrations/codex`).

`integrations/<id>/contract/` holds the snapshots: event names, fields, flags and routes, sorted, with no times and nothing personal. Keep only what XenoNet depends on, tens of kilobytes at most.

## A probe

`integrations/<id>/probe.mjs` reads the contract from the real thing:

```js
export async function probe({ dir, versions, run }) {
  await run("npm", ["install", "--prefix", dir, `@openai/codex@${versions["@openai/codex"]}`]);
  const { stdout } = await run(`${dir}/node_modules/.bin/codex`, ["--help"], { clean: true });
  return { files: { "contract/commands.json": { commands: commandsIn(stdout) } }, notes: [] };
}
```

- `dir` is an empty folder that is deleted afterwards. `versions` has a version for each upstream, by name.
- `run(cmd, args, { env, cwd, home, timeout, clean, input })` runs a program and gives `{ code, stdout, stderr }`. Nothing it runs gets this environment's tokens or keys.
- Run a harness with `clean: true`. It gets a home of its own (`home`, or one inside `dir`), none of this environment but made-up Anthropic and OpenAI keys, and a network with only this computer in it. A home alone isn't enough: Claude Code can find your sign-in outside it. Where a turn needs a model, start a made-up API on `127.0.0.1` in the probe, and never keep the keys it's sent.
- Give the same answer every time: sort lists, and leave out times, ids and paths.
- A clean run needs Linux, WSL or a Mac. Windows can't close the network, so it refuses to run there. On Ubuntu 23.10 and later, as a regular user, set `kernel.apparmor_restrict_unprivileged_userns` to 0 first.

## Adding an integration

1. Write `integrations/<id>/integration.json`, and a `probe.mjs` if it can be read without signing in.
2. `npm run integrations -- probe <id> --write` makes the snapshots.
3. Add a test beside the code that uses each snapshot, which reads it and holds the parser or settings against it.
4. `npm run integrations -- check`.
