# Muse

The [observer](../../../adapters/muse/src/observer.rs) identifies the Mac
app by its bundle ID, `com.meta.endo`. An open app appears idle. A closed
app appears unknown because local processes cannot show what the cloud
agent is doing.

The observer reports presence only. To receive events from a remote actor,
configure the [gateway](gateway.md). See [wake options](wake.md) for how
to receive a notification when messages arrive.
