// The XenoNet lab's settings and the pure parts of lab.mjs: which cells
// there are, which Adytum runs them, and the text of what the lab sends a
// guest. Nothing here runs a command, so the tests can check all of it.
import os from "node:os";
import path from "node:path";

// Every lab machine is an Adytum Lima cell behind one wall, on one named
// network: a Lima user-v2 switch, where the cells reach each other over
// unicast and reach the internet. Adytum's firewall keeps them off this
// Mac's loopback and its LAN, and its exec user has no sudo.
export const WALL = "wall_lab";
export const NETWORK = "net-lab";
// The Rust build of XenoNet needs more than Adytum's default 10 GiB disk.
export const SIZE = { cpus: 2, memoryMib: 4096, diskGib: 20 };

// The golden copy: built once, stopped, and never signed in to. Working
// cells are clones of it. Adytum pins one Linux image today.
export const BASES = {
  ubuntu: { cell: "adytum-lab-base-ubuntu", image: "ubuntu-24.04", os: "Ubuntu 24.04" },
};

// The working cells. A host id follows contracts.md and is never a
// machine's name: it's the id the owner gives each cell when it joins a
// network. vm1 runs in UTC and vm2 in a distant zone, so the hosts disagree
// on local time. Only vm1 asks Anthropic for plan usage, so the lab doesn't
// multiply those requests.
export const VMS = {
  vm1: { cell: "adytum-lab-vm1", base: "ubuntu", timezone: "UTC", env: {} },
  vm2: { cell: "adytum-lab-vm2", base: "ubuntu", timezone: "Pacific/Auckland", env: { XENONET_CLAUDE_USAGE: "off" } },
};

// Every cell the lab may own, for teardown, which removes by name and never
// by pattern: other cells on this Mac aren't the lab's. Working cells come
// first, so the golden copy goes last.
export const LAB_CELLS = [...Object.values(VMS).map((v) => v.cell), ...Object.values(BASES).map((b) => b.cell)];

// The peers: one more Lima cell, with containers on, that holds a container
// for each XenoNet peer. The peers join one network of their own through the
// throwaway identity (docs/design/test-identity.md), so no person is needed.
// The containers share a bridge on one named network, which carries mDNS;
// the cell sits behind the lab's wall like the others. Images are pinned by
// digest. The peers run Debian 12's Node image (git and curl are in it), so
// XenoNet is built in Debian 12's Rust image: the same libc.
export const PEERS = {
  cell: "adytum-lab-peers",
  network: "net-peers",
  size: { cpus: 4, memoryMib: 6144, diskGib: 20 },
  count: 3,
  max: 8,
  image: "docker.io/library/node:22-bookworm@sha256:452a97b71465cc1dfb61eddf8e5f3b6f156bab7de21f37d25d8a61eaccc24844",
  build: "docker.io/library/rust:1-bookworm@sha256:49b7b30d7c9511319995d1d5f6ad7a1859588064d6d8cb67dac487c548d71d86",
  // runc, not Adytum's default gVisor: a gVisor container on a named network
  // has no loopback (no `lo`, bind 127.0.0.1 fails), and XenoNet's API
  // listens on 127.0.0.1. The cell is still a VM behind the wall, and an open
  // runc container keeps Adytum's other rules (user 1000, no capabilities,
  // no new privileges, a pids limit).
  runtime: "runc",
  // The image's user and home, and where a peer keeps its run's state.
  home: "/home/node",
  stateDir: "/home/node/peer-state",
  // How long a run lasts (XENONET_THROWAWAY_HOURS, 1 at the least).
  hours: 1,
};
export const peerIds = (n = PEERS.count) => {
  if (!Number.isInteger(n) || n < 2 || n > PEERS.max) throw new Error(`the peers are 2 to ${PEERS.max}, not ${n}`);
  return Array.from({ length: n }, (_, i) => `p${i + 1}`);
};
export const isPeer = (id) => /^p[1-9]$/.test(id);
export const peerCell = (id) => {
  if (!isPeer(id)) throw new Error(`"${id}" isn't a peer (p1, p2, …)`);
  return `${PEERS.cell}-${id}`;
};
// Every cell the peers may own, which `peers rm` removes by name: never by
// a pattern against what Adytum lists.
export const PEER_CELLS = [...peerIds(PEERS.max).map(peerCell), PEERS.cell];
// What a peer's XenoNet reads, and what the lab's commands in its container
// need (the command and the credential it reads are under the state folder).
export const PEER_RUNTIME = `${PEERS.stateDir}/runtime`;

export const HOST_ID = /^[a-z][a-z0-9-]{1,31}$/;
export const DEMO_PORT = 47841;
export const REAL_PORT = 47840;
// A cell on a named network has one interface, the network's.
export const LAN_DEV = "eth0";
// Adytum's exec user. Every lab step runs as it; root comes only through
// `adytum exec --root` from this Mac.
export const LAB_USER = "cell";

// A shell in a cell as the lab user, for the owner: `adytum exec` gives a
// command no terminal, so this is Lima's own shell (as Lima's admin user,
// in Adytum's Lima folder), then sudo to the lab user.
export const shellLine = (cell) => `LIMA_HOME=~/.adytum/lima limactl shell ${cell} sudo -iu ${LAB_USER}`;

// Adytum at the commit XenoNet's Cargo.toml pins, so the lab's cells and
// the product's are made by the same code.
export function adytumPin(cargoToml) {
  const rev = /^adytum\s*=\s*\{[^}]*\brev\s*=\s*"([0-9a-f]{40})"/m.exec(cargoToml)?.[1];
  if (!rev) throw new Error("Cargo.toml pins no Adytum rev");
  return rev;
}

// Where the lab keeps its Adytum: the command, and the rev it was built
// from. XENONET_LAB_ADYTUM names another build, such as one from an Adytum
// checkout.
export function labPaths({ env = process.env, home = os.homedir() } = {}) {
  const root = path.join(home, ".xenonet-lab");
  return {
    root,
    adytum: env.XENONET_LAB_ADYTUM ? path.resolve(env.XENONET_LAB_ADYTUM) : path.join(root, "bin", "adytum"),
    adytumRev: path.join(root, "adytum.rev"),
    ownAdytum: !env.XENONET_LAB_ADYTUM,
  };
}

// What a working cell's services read from ~/.config/xenonet-lab/xenonet.env.
export function envFileText(env = {}) {
  return Object.entries(env)
    .map(([k, v]) => {
      if (!/^[A-Z][A-Z0-9_]*$/.test(k) || /[\n"\\$`]/.test(String(v))) throw new Error(`bad setting ${k}`);
      return `${k}=${v}\n`;
    })
    .join("");
}

// Values for guest.sh, set as environment variables above its text (the
// Node scripts inside it read them from there).
export const shq = (s) => `'${String(s).replace(/'/g, `'\\''`)}'`;
export function guestScript(step, vars, body) {
  if (!/^[a-z]+$/.test(step)) throw new Error(`bad step ${step}`);
  const header = Object.entries({ STEP: step, ...vars }).map(([k, v]) => {
    if (!/^[A-Z][A-Z0-9_]*$/.test(k)) throw new Error(`bad variable ${k}`);
    return `export ${k}=${shq(v)}`;
  });
  return `${header.join("\n")}\n${body}`;
}
