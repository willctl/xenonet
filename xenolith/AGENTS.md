# Working on Xenolith

Follow the [repository rules](../AGENTS.md) for concurrent work, commits and
public copy. Run commands here unless a guide specifies another directory.

- Keep examples and fixtures synthetic. Use an isolated `XENOLITH_HOME` and
  `XENOLITH_DIR` for tests. Keep credentials, host details and real memory out
  of Git, screenshots and test output.
- Xenolith runs independently. Import only the allowed XenoNet libraries.
  Keep networking dependencies in `net` and `service`. Preserve the
  [Markdown format](FORMAT.md) and the installed hook commands.
- Treat library files and model output as untrusted. Preserve authentication,
  space permissions, approval checks and the private file protections in
  [SECURITY.md](SECURITY.md).

## Choose the checks for your change

| Changing | Read or run |
| --- | --- |
| Rust | Run `bash scripts/check-rust.sh` before pushing. |
| Browser or tray window | Run the [Wasm checks](docs/development.md#build-and-check) in `ui/` and `npm run build` here. |
| Commands, hooks or installer | Build the binaries and run the relevant [behavior tests](docs/development.md#build-and-check). |
| Storage, access, sync or curator | Check the [invariants and their tests](docs/invariants.md) for the affected code. |
| Shared dependencies | Follow the [lockfile procedure](docs/development.md#build-and-check). |
| Release | Follow the [release checklist](docs/development.md#releases). |

Run `node scripts/check-public.mjs --staged` before publishing. Commit only
your own changes. Keep release files immutable.
