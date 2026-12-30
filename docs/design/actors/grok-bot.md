# Grok Bot

The [observer](../../../adapters/grok-bot/src/observer.rs) uses the desktop
app's process tree. A command outside the app bundle counts as local work
while it runs and for 30 seconds afterward. The observer groups commands
by minute and project and omits their arguments.

An open app without recent commands appears idle. If the app closes,
activity is unknown because the bot can keep running in the cloud.

Use a [webhook](wake.md) to notify a routine about waiting messages.
For session attribution, see the [actor interface](interface.md).
