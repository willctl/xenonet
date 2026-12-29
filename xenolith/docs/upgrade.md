# Upgrade a 1.x library

2.0 keeps who may use each space in a chain per space, in its state folder, and
writes a signed `xenolith-space.json` into each space folder it curates
([FORMAT.md](../FORMAT.md)). On a folder and state folder 1.x left, it does none of
that until you ask. Until then the service reads and writes the folder as 1.x
did, and `xenolith status` and `xenolith doctor` say the upgrade is waiting.

```bash
xenolith upgrade          # a dry run: what it would found, move aside, mark and bind
xenolith upgrade --run    # do it (the service must be running)
xenolith upgrade --undo   # take back exactly what --run did
```

`--run` moves the copies of spaces this machine followed from another under 1.x
into `1x-copies/` in the state folder, kept. It founds a chain for each space
this machine curates and writes its marker. It records each change in
`upgrade.json` in the state folder before making it. `--undo` takes back those
changes and nothing else, and works with the service stopped. 2.0 never deletes
a 1.x file: `xenolith doctor` lists them, with any notes that never reached
their curator, for you to delete once you no longer want a way back to 1.x. A
folder 2.0 makes itself, where nothing was before, is upgraded from the start.
Tokens made by 1.x don't work in 2.0: make each client's again with
`xenolith token create` once the 2.0 service runs ([Tokens](access.md#tokens)).

**Machines that synced under 1.x.** 1.x and 2.0 don't sync with each other,
so move every machine in one sitting:

1. On each machine that followed spaces from another, with 1.x still
   running, run `xenolith sync` until `xenolith sync status` shows nothing
   waiting. Then stop 1.x's service and curator on every machine.
2. With Xenolith stopped, copy the shared context folder, the config folder
   and the state folder ([What goes where](operations.md#what-goes-where)), and keep the
   1.10.0 archive.
3. Install 2.0 on every machine. Run `xenolith upgrade`, read what it would
   do, then `xenolith upgrade --run`: on the machine that curates the spaces
   first, then on the others. A machine that followed a space keeps its 1.x
   copy in `1x-copies/`; the space comes back by the join below.
4. Let the other machines reach the curating one: UDP 47851 open to them
   (or the port `sync.bind` names), or a relay in `sync.relays` when they
   are on other networks.
5. On the curating machine, `xenolith invite <space>... --level write`. On
   each other machine, within ten minutes, run the `xenolith join` line it
   printed and type the code. Check that the owner and the "founded as"
   hashes `join` prints are the ones `invite` printed.
6. `xenolith sync status` on both shows the space's members connected.

To go back to 1.x, in this order: run `xenolith upgrade --undo` on each
machine while 2.0 is still installed (it needs 2.0's manifest), stop 2.0,
restore the config and state folders from the copy, and install 1.10.0
again from its archive on every machine. 2.0 files the notes it takes into
the folder's inbox as 1.x does, so no note is left only in 2.0's state.
