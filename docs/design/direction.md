# XenoNet architecture

## Follow a session

1. [Adapters](../guide/integration-upkeep.md) read the records each supported
   app writes. Each adapter maps those records to [shared types](schemas.md).
2. The local `xenonet` service keeps the machine's store and builds the
   session map. The [Rust workspace](rust-core.md) separates that state
   from the HTTP API, commands, hooks and MCP servers.
3. [Desktop](../guide/components.md) displays the map. The CLI and MCP
   clients use the same service. A caller's grant determines which actions
   it can take. See [authorization](authorization.md).

## Across machines

Each machine joins a [network](network.md) under its own identity. Machines
exchange signed records and catch up after a disconnect. The [protocol
models](../../formal/README.md) exercise delivery and space membership.

[Actors](actors/interface.md) report activity and can receive work through
the [gateway](actors/gateway.md). [Sandbox controls](../guide/sandbox.md)
limit the commands that delegated sessions can run.

## Repository boundaries

| Repository | Owns | Where to check a change |
| --- | --- | --- |
| XenoNet | Session map, adapters, service, Desktop and integration with Xenolith | [Development guide](../guide/development.md) |
| [XenoLib](https://github.com/willctl/xenolib) | Shared Rust crates, protocol vectors and generated schemas | Crate tests and schema generation in XenoLib |
| [Xenolith](https://github.com/willctl/xenolith) | Memory library, curator, browser, hooks and installers | [Xenolith checks](https://github.com/willctl/xenolith/blob/main/docs/development.md) |

XenoNet runs independently of Xenolith. The [shared context guide](../guide/shared-context.md)
explains what appears on the map when Xenolith is present.
