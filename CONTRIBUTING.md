# Contributing to XenoNet

[Report a security issue privately](SECURITY.md). For other bugs, include
the platform, version and steps to reproduce with made-up data.

## Running from source

Install Git, [Node.js](https://nodejs.org) 22.13 or later and
[Rust through rustup](https://rustup.rs). The build uses the pinned toolchain.

```sh
git clone https://github.com/willctl/xenonet
cd xenonet
npm ci
npm run demo
```

Open [the demo](http://127.0.0.1:47841) for screenshots and UI checks.
It uses fictional sessions. Keep personal paths, session names and real
screenshots out of issues, commits and pull requests.

For Desktop, run `npm run app`. For the service and browser console with
live reload, run `npm run dev` and open [the dev console](http://127.0.0.1:47842).
Both use your sessions. XenoNet Dev has separate settings from the installed app.

## Checking a change

[Build the Xenolith test binaries](docs/guide/development.md#shared-libraries-and-xenolith)
before running the Rust suite.

```sh
npm test
npm run cargo -- test --workspace
```

| Change | Additional checks |
| --- | --- |
| Rust crates or adapters | `npm run lint:rust` |
| Console, Desktop, API, tokens or control channel | `npm run test:e2e` |
| Production page | `npm run build` |

For end-to-end tests, use a GPU or follow the [software rendering instructions](docs/guide/development.md#linux-and-wsl2-checks).
Failure screenshots go in `.xenonet/`.

## Sending a change

Branch from `main`. Keep each commit focused. Use a
[Conventional Commit](https://www.conventionalcommits.org) subject and a body
that explains why. Open a pull request against `main` with what changed
and how you checked it. Contributions use the [MIT license](LICENSE).

## Writing copy

Name the action and its result. Match commands and labels to the current
implementation. Use sentence case and review the
[writing guidance](https://github.com/cursor/plugins/blob/main/pstack/skills/unslop/SKILL.md).

## Release notes

Write user-visible changes, installation limits and required steps in the
annotated tag. Follow the [release checklist](docs/guide/releases.md).
