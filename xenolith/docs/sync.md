# Sync between machines

Each space has one curator: the Xenolith that files its notes into pages. A
space you start is curated where you start it. Another Xenolith that the
space's chain shares it with keeps a copy, where its sessions read pages and
leave notes as usual. Its notes and its edits of the copy go to the curator;
the curator's pages, removals and the last 7 days of its log come back to every
member as soon as they change. Sync is `xenolith/sync/2` over QUIC (iroh), in
the service alone, and starts once the upgrade from 1.x has run.

## Join with an invite

On the curator, make an invite for one Xenolith
(it needs the running service and the [owner key](access.md#the-owner-key)):

```bash
xenolith invite project:atlas --level write
```

It prints the invite, a code and the line to run on the other machine. Give the
code another way than the invite: `xenolith join` reads it from a prompt or
stdin, never an argument.

```bash
xenolith join xlj1_… --at 192.168.1.20:47851
```

An invite works once, for ten minutes, and five wrong codes retire it. The
joiner proves the code first, and follows nothing until the chains it was sent
check against the invite and share each space with its own key at its own
endpoint. It follows every space offered, or those `--only` names; `--all`
also follows the spaces the curator shares with it later. Xenolith's own
endpoint listens on UDP 47851 (`sync.bind` in config.json), only once a space
is shared with another Xenolith or an invite or a join needs it, and uses no
relay and no mDNS unless `sync.relays` or `sync.mdns` names them.
`"sync": {"endpoint": "off"}` keeps it closed.

## Use XenoNet

On a machine where XenoNet runs, Xenolith also
syncs over XenoNet's endpoint, with the members of the networks the machine is
in, and needs no invite for them. On Windows, XenoNet's forward is a named
pipe that isn't built yet, so shared mode is off there and Windows machines
join by invite. Xenolith reaches XenoNet's forward socket in
XenoNet's runtime folder (`sync.xenonet.socket` names another; `"sync":
{"xenonet": "off"}` turns shared mode off), after checking the socket and the
process on it are your account's, and asks there for an actor grant that names
`forward(xenolith/sync/2)` and its context key, proving it holds that key.
Allow it in XenoNet's window (Network settings, Shared context), with the
networks it may reach ticked; it asks you once. The grant goes from XenoNet to
Xenolith over the socket and into an owner-only file, never through a window,
a command's output or a chat. It lasts 30 days and renews itself while
Xenolith keeps coming back; taking it back in XenoNet's window ends shared
mode at once. `xenolith sync grant` (the grant on stdin) keeps one made
another way. XenoNet hands it copies of
its networks' chains and the person chains of their owners, which Xenolith
checks from genesis itself. A space reaches a network's members once its owner
is the person and it's shared into that network, both signed by one of the
person's devices with their presence. XenoNet's window does both: Network
settings, Shared context, lists the spaces this Xenolith curates with Make it
yours, Share into each network (first the ones the space's project is shared
into, marked "from the project") and Stop sharing. Xenolith drafts the entry
over the forward session, XenoNet checks the draft does what the button says,
your device signs it, and Xenolith appends it as the curator. When a project
stops being shared into a network, XenoNet tells Xenolith, which holds the
project's space back from that network at once; Stop sharing, which asks no
Touch ID, records it in the chain. From a terminal:

```bash
xenolith spaces draft project:atlas --move-owner prs_… --person-head …
xenolith spaces draft project:atlas --share-network net_… --level append --person-head …
xenolith spaces sequence project:atlas < signed-entry.json
```

`draft` prints the entry and the act to sign; XenoNet's window signs it with
the person's device; `sequence` appends it as the curator. A space made under
its name stays tied to its project by that name: `xenolith spaces bind
<space> --project prj_…` says whether it could be bound to the project's id,
which takes the person's signature, and the window doesn't offer that act
yet. The standalone owner
key alone can share a space into no network and can move it to no one but the
person. A peer over XenoNet counts only when its hello's grant is rooted at the
machine that owns the connection's endpoint, by the network's chain, and names
the context key that signed the hello. A space shared into one network is never
named to a machine in another. A note from another of your machines keeps its
`user` source only when that machine's device is one of yours in the space
owner's person chain.

## What travels

Notes and copy edits go to the curator alone. A replace
against a version the curator has changed since becomes a **proposal**, a held
change of kind "sync" that waits for your OK (`xenolith held --space <space>`).
A page the curator replaces or removes is kept in the copy's `.history/`. A
member keeps the curator's entries it took and serves them to other members
while the curator is away. Texts travel beside their entries, named by hash, so
`xenolith forget` drops them on every member of the spaces this Xenolith
curates. `xenolith sync status` shows this Xenolith's key and endpoint, each
space's members and who's connected, and shared mode.
[docs/sync-design.md](sync-design.md) says how sync/2, join/1 and
shared mode work, and what isn't built yet.

## One memory for your machines

One machine can be the **root** of your memory: it hosts and curates
`machine:local`, and the others read it and send it notes. A follower curates
nothing of it, can change none of its pages, and needs no Claude or Codex
sign-in for it.

1. On the root, share `machine:local`. With XenoNet, that is **Network settings
   › Shared context**: Allow, Make it yours, then Share into *network*, for every
   machine of that network
   ([the steps](../../docs/guide/shared-context.md#one-memory-for-your-machines)).
   For exactly one machine, or without XenoNet:

   ```bash
   xenolith invite machine:local
   ```

   and run the `xenolith join` line it prints on the other machine.
2. On each follower:

   ```bash
   xenolith root follow
   ```

   Its apps then use the root's memory for every call that names no space.
   `xenolith root` says whose memory a machine uses, and `xenolith root here`
   goes back to its own, which stays where it was.

An invite gives `append` unless you say otherwise: read, and send notes. Either
way the service's HTTP port stays on loopback; what crosses is
`xenolith/sync/2`, encrypted, from machines the space's chain admits. An edit
you make in a follower's copy is a proposal to the root, never a write.

`xenolith root follow` sets [the default space](access.md#the-default-space) to the
address the followed memory has here, such as `machine:local~l5goue`.
`xenolith spaces default` sets it to any other space.

1.x's sync (`/sync/v1`, peer tokens, pairing) is gone, and 1.x and 2.x don't
sync with each other. `xenolith doctor` names the files 1.x left; 2.0 never
deletes them.
