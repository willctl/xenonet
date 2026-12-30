# Hermes Agent

XenoNet tracks each Hermes profile separately. The default appears as
`actor:hermes`. A named profile appears as `actor:hermes-<profile>`.

The [observer](../../../adapters/hermes/src/observer.rs) reads process
and session metadata, the spawn ledger, gateway state and scheduled jobs.
A recent session in a running agent or a fresh gateway heartbeat with
active agents counts as working. An open app by itself counts as idle.

Observation leaves Hermes settings alone. To exchange messages, run
`xenonet connect hermes`, enable the plugin in Hermes and give it an actor
token. See [Actors](../../guide/actors.md) for permissions and setup.
