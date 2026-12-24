// A network with only this computer in it, for what a probe runs clean. A
// home of its own isn't enough to keep a harness from a person's account:
// Claude Code finds this machine's sign-in outside HOME and the environment
// (a keychain, for one). So a clean run can't reach any real API, whatever
// it finds, and a place that can't give it such a network refuses to run it.
//
// Linux: a network namespace, with the ports a probe itself listens on
// (its made-up API) carried in through Unix sockets. macOS: a seatbelt
// profile that leaves localhost alone. Windows has neither.
//
// Run as a program, it's the inside of the namespace: it brings up the
// loopback, listens on those ports, and runs the command.
import { spawn, spawnSync } from "node:child_process";
import fs from "node:fs";
import net from "node:net";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";

const SELF = fileURLToPath(import.meta.url);

// Listening is by the local address and connecting by the remote one: a
// connection out is never allowed for where it comes from.
const SEATBELT = '(version 1)(allow default)(deny network*)(allow network-bind (local ip "localhost:*"))(allow network-inbound (local ip "localhost:*"))(allow network-outbound (remote ip "localhost:*"))(allow network* (local unix-socket))(allow network* (remote unix-socket))';

// The loopback ports this process and those it started listen on.
export function listening() {
  const ports = new Map();
  for (const file of ["tcp", "tcp6"]) {
    let rows = [];
    try {
      rows = fs.readFileSync(`/proc/self/net/${file}`, "utf8").trim().split("\n").slice(1);
    } catch {
      // No IPv6 here.
    }
    for (const row of rows) {
      const f = row.trim().split(/\s+/);
      if (f[3] === "0A") ports.set(f[9], Number.parseInt(f[1].split(":")[1], 16));
    }
  }
  const parents = new Map();
  for (const pid of fs.readdirSync("/proc").filter((n) => /^\d+$/.test(n))) {
    try {
      parents.set(pid, fs.readFileSync(`/proc/${pid}/stat`, "utf8").replace(/^.*\) /s, "").split(" ")[1]);
    } catch {
      // Gone since.
    }
  }
  const mine = (pid) => {
    for (let at = pid; at && at !== "0"; at = parents.get(at)) if (at === String(process.pid)) return true;
    return false;
  };
  const found = new Set();
  for (const pid of parents.keys()) {
    if (!mine(pid)) continue;
    try {
      for (const fd of fs.readdirSync(`/proc/${pid}/fd`)) {
        const inode = /^socket:\[(\d+)\]$/.exec(fs.readlinkSync(`/proc/${pid}/fd/${fd}`))?.[1];
        if (inode && ports.has(inode)) found.add(ports.get(inode));
      }
    } catch {
      // Gone since, or a descriptor that closed.
    }
  }
  return [...found];
}

const carry = (from, to) => {
  from.on("error", () => to.destroy());
  to.on("error", () => from.destroy());
  from.on("close", () => to.destroy());
  to.on("close", () => from.destroy());
  from.pipe(to);
  to.pipe(from);
};

// The command that runs `cmd` with `args` in such a network, and `done` to
// call when it has ended. Throws where there's no such network.
export async function closed(cmd, args) {
  if (process.platform === "darwin") return { cmd: "/usr/bin/sandbox-exec", args: ["-p", SEATBELT, cmd, ...args], done() {} };
  if (process.platform !== "linux") throw new Error("a clean run needs a network of its own, which Windows doesn't give: run the probe on Linux, in WSL or on a Mac");
  const enter = ["--user", "--map-current-user", "--keep-caps", "--net", "--"];
  const can = spawnSync("unshare", [...enter, process.execPath, SELF, "--check"], { encoding: "utf8", env: { PATH: process.env.PATH } });
  if (can.status !== 0) throw new Error(`a clean run needs a network of its own, and this machine wouldn't give one: ${(can.error?.message ?? can.stderr).trim().split("\n")[0]} (Ubuntu refuses it until kernel.apparmor_restrict_unprivileged_userns is 0)`);
  // A short path: a Unix socket's is at most 107 bytes.
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), "net-"));
  const servers = [];
  for (const port of listening()) {
    const server = net.createServer((c) => carry(c, net.connect(port, "127.0.0.1")));
    server.unref();
    await new Promise((resolve, reject) => server.once("error", reject).listen(path.join(dir, String(port)), resolve));
    servers.push(server);
  }
  return {
    cmd: "unshare",
    args: [...enter, process.execPath, SELF, dir, cmd, ...args],
    done() {
      for (const s of servers) s.close();
      fs.rmSync(dir, { recursive: true, force: true });
    },
  };
}

// `ip` isn't on every machine, nor Python: one of them is nearly always.
function loopback() {
  const up = "import socket,fcntl,struct;fcntl.ioctl(socket.socket(),0x8914,struct.pack('16sh',b'lo',0x49))";
  for (const [cmd, args] of [["ip", ["link", "set", "lo", "up"]], ["python3", ["-I", "-c", up]]]) if (spawnSync(cmd, args, { stdio: "ignore" }).status === 0) return;
  throw new Error("couldn't bring up the loopback: it takes ip or python3");
}

async function inside([dir, cmd, ...args]) {
  loopback();
  if (dir === "--check") return 0;
  for (const name of fs.readdirSync(dir)) {
    const server = net.createServer((c) => carry(c, net.connect(path.join(dir, name))));
    await new Promise((resolve, reject) => server.once("error", reject).listen(Number(name), "127.0.0.1", resolve));
  }
  return new Promise((resolve) => {
    const child = spawn(cmd, args, { stdio: "inherit" });
    child.on("error", (e) => {
      process.stderr.write(`${cmd} couldn't start: ${e.code}\n`);
      resolve(127);
    });
    child.on("exit", (code, signal) => resolve(code ?? 128 + (os.constants.signals[signal] ?? 0)));
  });
}

if (process.argv[1] === SELF) {
  inside(process.argv.slice(2)).then(
    (code) => process.exit(code),
    (e) => {
      process.stderr.write(`${e.message}\n`);
      process.exit(126);
    },
  );
}
