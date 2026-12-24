# The XenoNet lab's steps inside a cell, run as Adytum's exec user (cell),
# or as root for the root steps at the end. lab.mjs sends this through
# `adytum exec` to `bash -s`, with the values a step needs set above this
# text, so nothing from the Mac's environment comes along.
set -euo pipefail
umask 022
export PATH="$HOME/bin:$HOME/.local/bin:$HOME/.local/node/bin:$HOME/.cargo/bin:/usr/local/bin:/usr/bin:/usr/sbin:/bin:/sbin"
export DISABLE_AUTOUPDATER=1
# `adytum exec` starts no login session, so systemctl --user needs to be told
# where the user's manager is (it runs without a login: linger, below).
export XDG_RUNTIME_DIR="/run/user/$(id -u)"
export DBUS_SESSION_BUS_ADDRESS="unix:path=$XDG_RUNTIME_DIR/bus"

say() { printf '  %s\n' "$*"; }
health() { curl -fsS -m 5 "http://127.0.0.1:$1/api/health"; }

# Node, Codex and Claude Code at the versions in versions.json, rustup for
# building XenoNet, the demo world's made-up git identity, and the checkout
# lab.mjs pushes XenoNet to.
tools() {
  [ "$(uname -m)" = aarch64 ] || { echo "versions.json pins Node for linux-arm64, and this VM is $(uname -m)" >&2; exit 1; }
  mkdir -p "$HOME/.local/bin"

  if [ "$(node --version 2>/dev/null || true)" != "v$NODE_VERSION" ]; then
    local tmp tarball="node-v$NODE_VERSION-linux-arm64.tar.xz"
    tmp="$(mktemp -d)"
    curl -fsSL --retry 3 -o "$tmp/$tarball" "https://nodejs.org/dist/v$NODE_VERSION/$tarball"
    curl -fsSL --retry 3 -o "$tmp/SHASUMS256.txt" "https://nodejs.org/dist/v$NODE_VERSION/SHASUMS256.txt"
    # The tarball has to match versions.json and the release's own list.
    (cd "$tmp" && printf '%s  %s\n' "$NODE_SHA256" "$tarball" | sha256sum -c --quiet - && grep -E "  $tarball\$" SHASUMS256.txt | sha256sum -c --quiet -)
    rm -rf "$HOME/.local/node.new"
    mkdir -p "$HOME/.local/node.new"
    tar -xJf "$tmp/$tarball" -C "$HOME/.local/node.new" --strip-components=1
    rm -rf "$HOME/.local/node" "$tmp"
    mv "$HOME/.local/node.new" "$HOME/.local/node"
  fi
  say "node $(node --version)"

  # Global packages go under ~/.local, so their commands land in
  # ~/.local/bin with claude's and xenonet's.
  npm config set prefix "$HOME/.local"
  npm config set fund false
  npm config set audit false
  npm config set update-notifier false
  if [ "$(codex --version 2>/dev/null || true)" != "codex-cli $CODEX_VERSION" ]; then
    npm install --global --loglevel=error "@openai/codex@$CODEX_VERSION"
  fi
  say "$(codex --version)"
  # Sign-ins go to ~/.codex/auth.json, as on the development Mac, rather
  # than a keyring.
  mkdir -p "$HOME/.codex"
  [ -e "$HOME/.codex/config.toml" ] || printf '%s\n' '# Sign-ins go to ~/.codex/auth.json, as on the development Mac.' 'cli_auth_credentials_store = "file"' >"$HOME/.codex/config.toml"

  # Claude Code's native installer, pinned. It stays at that version.
  if [ "$(claude --version 2>/dev/null | cut -d' ' -f1 || true)" != "$CLAUDE_VERSION" ]; then
    curl -fsSL https://claude.ai/install.sh | bash -s "$CLAUDE_VERSION"
  fi
  node -e '
    const fs = require("fs"), path = require("path"), file = process.argv[1];
    let s = {};
    try { s = JSON.parse(fs.readFileSync(file, "utf8")); } catch {}
    s.env = { ...s.env, DISABLE_AUTOUPDATER: "1" };
    fs.mkdirSync(path.dirname(file), { recursive: true });
    fs.writeFileSync(file, JSON.stringify(s, null, 2) + "\n");
  ' "$HOME/.claude/settings.json"
  say "claude $(claude --version)"

  # rustup alone: the toolchain is the one the checkout's
  # rust-toolchain.toml pins, installed at each deploy.
  if ! command -v rustup >/dev/null; then
    curl --proto '=https' --tlsv1.2 -fsSL --retry 3 https://sh.rustup.rs | sh -s -- -y -q --profile minimal --default-toolchain none --no-modify-path
  fi
  say "$(rustup --version 2>/dev/null)"

  git config --global user.name Nova
  git config --global user.email nova@example.com
  git config --global init.defaultBranch main
  if [ ! -d "$HOME/xenonet/.git" ]; then
    git init -q -b lab "$HOME/xenonet"
  fi
}

# The commit the checkout has on BRANCH, or nothing, so the lab can send
# only what the cell lacks.
have() {
  git -C "$HOME/xenonet" rev-parse -q --verify "refs/heads/$BRANCH^{commit}" 2>/dev/null || true
}

# XenoNet's code arrives as a git bundle (lab.mjs puts it in BUNDLE), so a
# cell needs no GitHub access. SHA goes on BRANCH; on lab, the branch that's
# checked out, the files follow.
receive() {
  git -C "$HOME/xenonet" fetch -q --update-head-ok "$BUNDLE" "+$SHA:refs/heads/$BRANCH"
  if [ "$BRANCH" = lab ]; then git -C "$HOME/xenonet" reset -q --hard "$SHA"; fi
  rm -f "$BUNDLE"
}

# After a push: the xenonet binary built from it, the xenonet command, and
# the services' units. Services already enabled restart on the new build.
deploy() {
  cd "$HOME/xenonet"
  git log -1 --format='  xenonet %h %s'
  rustup toolchain install
  CARGO_PROFILE_DEV_DEBUG=0 cargo build -q -p xenonet-cli
  target/debug/xenonet install
  mkdir -p "$HOME/.config/systemd/user" "$HOME/.config/xenonet-lab"
  unit "" "XenoNet, the lab host's own" >"$HOME/.config/systemd/user/xenonet.service"
  unit " --demo" "XenoNet's demo, with made-up data" >"$HOME/.config/systemd/user/xenonet-demo.service"
  systemctl --user daemon-reload
  local u restarted=0
  for u in xenonet xenonet-demo; do
    if systemctl --user -q is-enabled "$u" 2>/dev/null; then systemctl --user restart "$u"; restarted=1; fi
  done
  if [ "$restarted" = 1 ]; then answering; fi
}

# The real XenoNet stopped or started, for the checks that take a machine
# off its network.
stopreal() {
  systemctl --user stop xenonet.service
}

startreal() {
  systemctl --user start xenonet.service
}

# Until both XenoNets answer, for a minute at most.
answering() {
  local i
  for i in $(seq 1 60); do
    if health 47840 >/dev/null 2>&1 && health 47841 >/dev/null 2>&1; then return 0; fi
    sleep 1
  done
}

unit() {
  cat <<EOF
# Written by the XenoNet lab (scripts/lab). Settings for this VM are in
# ~/.config/xenonet-lab/xenonet.env.
[Unit]
Description=$2

[Service]
Environment=PATH=%h/.local/bin:%h/.local/node/bin:/usr/local/bin:/usr/bin:/bin
EnvironmentFile=-%h/.config/xenonet-lab/xenonet.env
ExecStart=%h/xenonet/target/debug/xenonet serve$1
Restart=on-failure
RestartSec=5

[Install]
WantedBy=default.target
EOF
}

# The golden copy runs the demo server once, to see it answer, then forgets
# it: no XenoNet state goes into a golden copy for its clones to share.
smoke() {
  cd "$HOME/xenonet"
  target/debug/xenonet serve --demo >/tmp/xenonet-smoke.log 2>&1 &
  local pid=$! i answer
  for i in $(seq 1 60); do
    if health 47841 >/dev/null 2>&1; then break; fi
    sleep 1
  done
  answer="$(health 47841)"
  say "the demo XenoNet answers: ${answer:0:100}…"
  kill "$pid"
  wait "$pid" 2>/dev/null || true
  forget
}

forget() {
  rm -rf "$HOME/.local/state/xenonet" "$HOME/.cache/xenonet" /tmp/xenonet-demo-* /tmp/xenonet-smoke.log
}

# Before a golden copy stops: leftovers from the installs, Claude Code's ids
# for this machine (each clone makes its own on first run, rather than all
# of them sharing one), and what the VM has downloaded since it booted.
seal() {
  forget
  rm -rf "$HOME/.claude/downloads" "$HOME/.claude/backups" "$HOME/.claude/sessions"
  node -e '
    const fs = require("fs"), file = process.argv[1];
    let s;
    try { s = JSON.parse(fs.readFileSync(file, "utf8")); } catch { process.exit(0); }
    for (const k of ["machineID", "userID", "firstStartTime"]) delete s[k];
    fs.writeFileSync(file, JSON.stringify(s, null, 2) + "\n", { mode: 0o600 });
  ' "$HOME/.claude.json"
  local nic
  nic="$(ip -o route show default | awk '{print $5; exit}')"
  say "downloaded since boot: $(( $(cat "/sys/class/net/$nic/statistics/rx_bytes") / 1000000 )) MB"
}


# One working VM's settings: its environment and its two XenoNets. The VM
# gets its host id in a network when the owner joins it to one.
vm() {
  mkdir -p "$HOME/.config/xenonet-lab"
  printf '%s' "$XENONET_ENV" >"$HOME/.config/xenonet-lab/xenonet.env"
  systemctl --user daemon-reload
  systemctl --user enable xenonet.service xenonet-demo.service
  systemctl --user restart xenonet.service xenonet-demo.service
  answering
}

# What `npm run lab -- status` shows, one fact per line.
facts() {
  local v
  echo "commit=$(git -C "$HOME/xenonet" log -1 --format='%h %s' 2>/dev/null || echo none)"
  for v in xenonet xenonet-demo; do echo "$v=$(systemctl --user is-active "$v" 2>/dev/null || true)"; done
  echo "health-47840=$(health 47840 2>/dev/null | head -c 60 || true)"
  echo "health-47841=$(health 47841 2>/dev/null | head -c 60 || true)"
  echo "lan=$(ip -o -4 addr show dev "$LAN_DEV" 2>/dev/null | awk '{print $4}' | paste -sd, -)"
  echo "zone=$(timedatectl show -p Timezone --value 2>/dev/null || true)"
  # Read from the installs rather than run: starting Claude Code writes ids
  # into ~/.claude.json.
  echo "versions=$(node --version 2>/dev/null) · claude $(basename "$(readlink -f "$HOME/.local/bin/claude" 2>/dev/null)") · codex $(node -p 'require(process.env.HOME + "/.local/lib/node_modules/@openai/codex/package.json").version' 2>/dev/null)"
}

# The subjects of the commits the VM's XenoNet was built from, newest
# first: the transport checks look in them for the phase 5 commits they
# wait on.
subjects() {
  git -C "$HOME/xenonet" log --format=%s -n 5000 2>/dev/null || true
}

# The cell's addresses on the lab's LAN (LAN_DEV), as `ip -j` gives them.
lanaddrs() {
  if command -v ip >/dev/null; then
    ip -j addr show dev "$LAN_DEV"
  else
    # A peer's container has no `ip`: Node gives the same addresses, in the
    # shape `ip -j` has.
    node -e 'const a = require("os").networkInterfaces()[process.env.LAN_DEV] ?? []; console.log(JSON.stringify([{ addr_info: a.map((x) => ({ local: x.address, mac: x.mac })) }]));'
  fi
}

# Lima's name for the Mac, host.lima.internal: on user-v2, the gateway that
# forwards to the Mac's 127.0.0.1 and carries the Mac's SSH into the cell.
hostaddr() {
  getent hosts host.lima.internal | awk '{print $1}'
}

# Every address a guest could take for the Mac, one a line: that name, each
# default gateway, and Lima's user-mode host address.
macgateways() {
  { hostaddr; ip -4 route show default | awk '{print $3}'; echo 192.168.5.2; } | sort -u
}

# This VM's XenoNet's network, as `xenonet net status --json` gives it, or
# nothing when the build or the service can't say.
netstate() {
  xenonet net status --json 2>/dev/null || true
}

# A stand-in session: a made-up Claude Code session in ~/Projects/$PROJECT,
# which XenoNet hears of through its hook (`xenonet hook claude`,
# SessionStart), and which calls the engine's tools through `xenonet mcp`,
# as a real session's would.
# CALLS is a JSON list of {name, arguments, until, within}: with until,
# the call is made again every half second, for `within` ms at most, until
# its answer has that text in it. Each answer is printed as a JSON line,
# with the VM's clock at the call. END=1 ends the session after the calls.
# It runs as `claude`, since XenoNet takes a request in a Claude Code
# session's name only from under a program of that name.
standin() {
  (exec -a claude node - <<'EOF'
const { spawn, spawnSync } = require("child_process");
const fs = require("fs");
const path = require("path");
const env = process.env;
const id = env.SESSION;
const cwd = path.join(env.HOME, "Projects", env.PROJECT);
const dir = path.join(env.HOME, ".claude", "projects", cwd.replace(/[^A-Za-z0-9]/g, "-"));
const transcript = path.join(dir, `${id}.jsonl`);
const out = (o) => process.stdout.write(JSON.stringify(o) + "\n");
const hook = (event, more) => spawnSync("xenonet", ["hook", "claude"], { input: JSON.stringify({ session_id: id, transcript_path: transcript, cwd, hook_event_name: event, ...more }), encoding: "utf8", timeout: 15000 });
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

async function main() {
  if (env.REGISTER !== "0") {
    fs.mkdirSync(dir, { recursive: true });
    if (!fs.existsSync(transcript)) fs.writeFileSync(transcript, "");
    hook("SessionStart", { source: "startup" });
  }
  const calls = JSON.parse(env.CALLS || "[]");
  if (calls.length) {
    const mcp = spawn("xenonet", ["mcp"], { cwd, env: { ...env, CLAUDE_CODE_SESSION_ID: id, XENONET_PORT: "47840" }, stdio: ["pipe", "pipe", "ignore"] });
    const waiting = new Map();
    let buf = "";
    let n = 0;
    mcp.stdout.on("data", (d) => {
      buf += d;
      for (let i; (i = buf.indexOf("\n")) >= 0; ) {
        const line = buf.slice(0, i);
        buf = buf.slice(i + 1);
        try {
          const m = JSON.parse(line);
          if (waiting.has(m.id)) waiting.get(m.id)(m);
        } catch {}
      }
    });
    const rpc = (method, params, ms = 150000) =>
      new Promise((resolve, reject) => {
        const k = ++n;
        const timer = setTimeout(() => waiting.delete(k) && reject(new Error(`${method} got no answer`)), ms);
        waiting.set(k, (m) => (clearTimeout(timer), waiting.delete(k), resolve(m)));
        mcp.stdin.write(JSON.stringify({ jsonrpc: "2.0", id: k, method, params }) + "\n");
      });
    await rpc("initialize", { protocolVersion: "2025-11-25", capabilities: {}, clientInfo: { name: "xenonet-lab", version: "1" } }, 30000);
    mcp.stdin.write(JSON.stringify({ jsonrpc: "2.0", method: "notifications/initialized" }) + "\n");
    out({ ready: true, at: Date.now() });
    for (const c of calls) {
      const until = Date.now() + (c.within ?? 0);
      for (;;) {
        const at = Date.now();
        const m = await rpc("tools/call", { name: c.name, arguments: c.arguments ?? {} });
        const text = (m.result?.content ?? []).map((x) => x.text ?? "").join("\n") || m.error?.message || "";
        const found = c.until ? text.includes(c.until) : undefined;
        if (!c.until || found || Date.now() >= until) {
          out({ name: c.name, at, done: Date.now(), error: Boolean(m.error || m.result?.isError), found, text });
          break;
        }
        await sleep(500);
      }
    }
    mcp.kill();
  }
  if (env.END === "1") {
    hook("SessionEnd", { reason: "other" });
    fs.rmSync(transcript, { force: true });
  }
}
main().catch((e) => {
  out({ error: String(e?.message ?? e) });
  process.exit(1);
});
EOF
  )
}

# The lab's own relays for the relay checks: iroh-relay, built at the
# version versions.json pins with its server feature and its own lockfile,
# from a config file, with TLS from the lab's CA (made here once, in
# ~/.local/share/xenonet-lab/relay) on a certificate for this VM's LAN
# address. RELAY names one: a and b, which the lab's network lists, and
# elsewhere, which it doesn't. Each runs as a transient user service, so it
# stops with `relayoff` or the VM. The first build takes a few minutes.
RELAY_DIR="$HOME/.local/share/xenonet-lab/relay"

relay_ports() {
  case "$1" in
    a) echo "3340 3443 9090 true" ;;
    b) echo "3341 4443 9091 false" ;;
    elsewhere) echo "3342 5443 9092 false" ;;
    *) echo "no relay named $1" >&2; exit 1 ;;
  esac
}

relay_certs() {
  local ip="$1"
  mkdir -p "$RELAY_DIR"
  chmod 700 "$RELAY_DIR"
  command -v openssl >/dev/null || { echo "openssl isn't in this VM" >&2; exit 1; }
  if [ ! -s "$RELAY_DIR/ca.pem" ]; then
    openssl req -x509 -newkey ec -pkeyopt ec_paramgen_curve:P-256 -nodes -days 365 \
      -subj "/CN=XenoNet lab relay CA" -addext "basicConstraints=critical,CA:TRUE" -addext "keyUsage=critical,keyCertSign,cRLSign" \
      -keyout "$RELAY_DIR/ca.key" -out "$RELAY_DIR/ca.pem" 2>/dev/null
  fi
  if [ ! -s "$RELAY_DIR/relay.pem" ] || [ "$(cat "$RELAY_DIR/relay.ip" 2>/dev/null)" != "$ip" ]; then
    openssl req -new -newkey ec -pkeyopt ec_paramgen_curve:P-256 -nodes -subj "/CN=$ip" \
      -keyout "$RELAY_DIR/relay.key" -out "$RELAY_DIR/relay.csr" 2>/dev/null
    printf 'subjectAltName=IP:%s\nbasicConstraints=CA:FALSE\nkeyUsage=critical,digitalSignature\nextendedKeyUsage=serverAuth\n' "$ip" >"$RELAY_DIR/relay.ext"
    openssl x509 -req -in "$RELAY_DIR/relay.csr" -CA "$RELAY_DIR/ca.pem" -CAkey "$RELAY_DIR/ca.key" -CAcreateserial \
      -days 90 -extfile "$RELAY_DIR/relay.ext" -out "$RELAY_DIR/relay.pem" 2>/dev/null
    echo "$ip" >"$RELAY_DIR/relay.ip"
  fi
}

# In the peers' cell, RELAY_IP is the address the peers reach it at (their
# bridge's) and RELAY_BIN the iroh-relay `peerrelaybuild` built; in a VM,
# the VM's own LAN address and the one it builds itself.
relay() {
  local bin="${RELAY_BIN:-$HOME/.local/bin/iroh-relay}"
  if [ -z "${RELAY_BIN:-}" ] && [ "$("$bin" --version 2>/dev/null | awk '{print $2}')" != "$RELAY_VERSION" ]; then
    (cd "$HOME/xenonet" && rustup toolchain install >/dev/null && cargo install -q --locked --features server --root "$HOME/.local" iroh-relay --version "$RELAY_VERSION")
  fi
  local ip http https metrics qad
  ip="${RELAY_IP:-$(ip -o -4 addr show dev "$LAN_DEV" | awk '{print $4}' | cut -d/ -f1 | head -1)}"
  read -r http https metrics qad <<<"$(relay_ports "$RELAY")"
  relay_certs "$ip"
  cat >"$RELAY_DIR/$RELAY.toml" <<EOF
# The lab's relay $RELAY (scripts/lab/guest.sh).
enable_relay = true
http_bind_addr = "0.0.0.0:$http"
enable_quic_addr_discovery = $qad
enable_metrics = true
metrics_bind_addr = "127.0.0.1:$metrics"

[tls]
https_bind_addr = "0.0.0.0:$https"
quic_bind_addr = "0.0.0.0:7842"
cert_mode = "Manual"
manual_cert_path = "$RELAY_DIR/relay.pem"
manual_key_path = "$RELAY_DIR/relay.key"
EOF
  relayoff
  if [ -n "${RELAY_BIN:-}" ]; then
    # The peers' cell has no user manager for the lab user: a process of its
    # own, which `relayoff` stops by its pid file.
    setsid nohup "$bin" --config-path "$RELAY_DIR/$RELAY.toml" >"$RELAY_DIR/$RELAY.log" 2>&1 </dev/null &
    echo $! >"$RELAY_DIR/$RELAY.pid"
  else
    systemd-run --user -q --collect --unit="xenonet-lab-relay-$RELAY" "$bin" --config-path "$RELAY_DIR/$RELAY.toml"
  fi
  local i
  for i in $(seq 1 30); do
    if curl -fs -o /dev/null -m 2 --cacert "$RELAY_DIR/ca.pem" "https://$ip:$https/healthz"; then echo "relay=https://$ip:$https"; return 0; fi
    sleep 1
  done
  echo "iroh-relay $RELAY didn't answer on https://$ip:$https" >&2
  exit 1
}

# Stops the relay RELAY names, or every one of the lab's.
relayoff() {
  local f pid
  systemctl --user stop "xenonet-lab-relay-${RELAY:-*}.service" 2>/dev/null || true
  for f in "$RELAY_DIR"/${RELAY:-*}.pid; do
    [ -f "$f" ] || continue
    pid="$(cat "$f")"
    kill "$pid" 2>/dev/null || true
    rm -f "$f"
  done
}

# The lab's CA, base64 on one line, for the other VMs to trust.
relayca() {
  echo "ca=$(base64 -w0 "$RELAY_DIR/ca.pem")"
}

# The CA (CA_PEM, base64) in XenoNet's relay-ca.pem, the per-machine
# setting for relays with a CA of their own; XenoNet starts again when it
# changed, since the endpoint reads it when it starts.
trustca() {
  local dir="$HOME/.local/state/xenonet/network" pem
  # A peer's XenoNet keeps its state under ~/peer-state and has no service
  # unit: it starts again as `peerstart` starts it.
  [ -n "${PEER:-}" ] && dir="$HOME/peer-state/network"
  pem="$(printf %s "$CA_PEM" | base64 -d)"
  mkdir -p "$dir"
  if [ "$(cat "$dir/relay-ca.pem" 2>/dev/null)" != "$pem" ]; then
    printf '%s\n' "$pem" >"$dir/relay-ca.pem"
    if [ -n "${PEER:-}" ]; then peerstart; else systemctl --user restart xenonet.service; fi
    echo changed
  fi
}

# A relay of this machine's own (URL), in (ADD=1) or out.
ownrelay() {
  if [ "$ADD" = 1 ]; then xenonet net relay add "$URL" --mine --json >/dev/null; else xenonet net relay remove "$URL" --mine --json >/dev/null || true; fi
}

# The metrics of the relay RELAY names, from 127.0.0.1.
relaymetrics() {
  local http https metrics qad
  read -r http https metrics qad <<<"$(relay_ports "$RELAY")"
  curl -fsS -m 5 "http://127.0.0.1:$metrics/metrics" || true
}

# One UDP datagram, NONCE, to ADDR:PORT, or to the multicast group GROUP,
# from the address of the interface DEV; and a listener on DEV that waits
# 5 s for it, printing `ready` once it listens, then `got` or `none`.
udpsend() {
  node - <<'EOF'
const dgram = require("dgram");
const os = require("os");
const { ADDR, GROUP, PORT, NONCE, DEV } = process.env;
const mine = (os.networkInterfaces()[DEV] ?? []).find((a) => a.family === "IPv4")?.address;
const s = dgram.createSocket("udp4");
s.bind(0, mine, () => {
  if (GROUP) {
    s.setMulticastInterface(mine);
    s.setMulticastTTL(1);
  }
  s.send(NONCE, Number(PORT), GROUP || ADDR, (err) => {
    if (err) console.error(err.message);
    s.close();
  });
});
EOF
}

udplisten() {
  node - <<'EOF'
const dgram = require("dgram");
const os = require("os");
const { GROUP, PORT, NONCE, DEV } = process.env;
const mine = (os.networkInterfaces()[DEV] ?? []).find((a) => a.family === "IPv4")?.address;
const s = dgram.createSocket({ type: "udp4", reuseAddr: true });
const done = (word) => (console.log(word), s.close(), process.exit(0));
s.on("message", (m) => String(m) === NONCE && done("got"));
s.bind(Number(PORT), GROUP ? undefined : mine, () => {
  if (GROUP) s.addMembership(GROUP, mine);
  console.log("ready");
  setTimeout(() => done("none"), 5000);
});
EOF
}

# ---------- the peers (README.md, "The peers") ----------
#
# The peers' Lima cell compiles XenoNet in a Rust container (so its libc is
# the peers' Node image's), and each peer is a container that runs
# xenonet-throwaway. These steps run in the Lima cell, or inside a peer.

# In the peers' cell, as the lab user: the checkout lab.mjs pushes XenoNet
# to, with the demo world's made-up git identity.
peerinit() {
  git config --global user.name Nova
  git config --global user.email nova@example.com
  git config --global init.defaultBranch main
  if [ ! -d "$HOME/xenonet/.git" ]; then
    git init -q -b lab "$HOME/xenonet"
  fi
}

# As root in the peers' cell: the two programs, built in BUILD_IMAGE from the
# checkout's lab branch, into ~/peers-bin, stripped. `xenonet` is built
# before the feature build, which only adds xenonet-throwaway (docs/design/
# test-identity.md, section 3); the commit built is in built-from, so a
# build of the same commit is skipped. Cargo's downloads stay in the cell.
peerbuild() {
  local home="/home/$LAB_USER" sha
  # nerdctl takes its runtime folder from this, and root has no /run/user.
  unset XDG_RUNTIME_DIR DBUS_SESSION_BUS_ADDRESS
  sha="$(git -c safe.directory='*' -C "$home/xenonet" rev-parse HEAD)"
  if [ "$(cat "$home/peers-bin/built-from" 2>/dev/null || true)" = "$sha" ]; then
    echo "built=already"
    return 0
  fi
  mkdir -p "$home/.cache/peers-cargo/registry" "$home/.cache/peers-cargo/git" "$home/peers-bin"
  nerdctl run --rm \
    -v "$home/xenonet:/src" -v "$home/peers-bin:/out" \
    -v "$home/.cache/peers-cargo/registry:/usr/local/cargo/registry" -v "$home/.cache/peers-cargo/git:/usr/local/cargo/git" \
    -w /src -e CARGO_PROFILE_DEV_DEBUG=0 -e CARGO_TERM_COLOR=never -e CARGO_INCREMENTAL=0 \
    "$BUILD_IMAGE" bash -ec '
      git config --global --add safe.directory "*"
      rustup toolchain install >/dev/null 2>&1
      cargo build -q -p xenonet-cli
      strip -o /out/xenonet target/debug/xenonet
      cargo build -q -p xenonet-cli --features throwaway,lab-log --bin xenonet-throwaway
      strip -o /out/xenonet-throwaway target/debug/xenonet-throwaway
    '
  chown -R "$LAB_USER:" "$home/peers-bin" "$home/.cache/peers-cargo"
  printf '%s\n' "$sha" >"$home/peers-bin/built-from"
  echo "built=$sha"
}

# The commit the peers' programs were built from.
peersha() {
  cat "$HOME/peers-bin/built-from"
}

# Inside a peer. The run's id is in ~/run-id, its state under ~/peer-state.
peer_pid() {
  cat "$HOME/serve.pid" 2>/dev/null || true
}

peerstop() {
  local pid i
  pid="$(peer_pid)"
  [ -n "$pid" ] && kill -0 "$pid" 2>/dev/null || return 0
  kill "$pid" 2>/dev/null || true
  for i in $(seq 1 50); do
    kill -0 "$pid" 2>/dev/null || return 0
    sleep 0.2
  done
  kill -9 "$pid" 2>/dev/null || true
}

# xenonet-throwaway serve, as the run in ~/run-id (docs/design/test-identity.md,
# section 3): its own instance and state folder, an hour at most, and no
# request to Anthropic for a plan's usage. It comes up when its API answers.
peerstart() {
  local state="$HOME/peer-state" i
  peerstop
  mkdir -p "$state"
  # The lab build only: iroh's logs in serve.log, when the lab asked for them.
  [ -f "$HOME/rust-log" ] && export RUST_LOG="$(cat "$HOME/rust-log")"
  XENONET_INSTANCE=throwaway XENONET_STATE_DIR="$state" XENONET_RUNTIME_DIR="$state/runtime" \
    XENONET_THROWAWAY="$(cat "$HOME/run-id")" XENONET_THROWAWAY_HOURS="$HOURS" XENONET_PORT=47840 XENONET_CLAUDE_USAGE=off \
    setsid nohup "$HOME/bin/xenonet-throwaway" serve >>"$HOME/serve.log" 2>&1 </dev/null &
  echo $! >"$HOME/serve.pid"
  for i in $(seq 1 60); do
    if health 47840 >/dev/null 2>&1; then return 0; fi
    kill -0 "$(peer_pid)" 2>/dev/null || { echo "xenonet-throwaway stopped: $(tail -n 3 "$HOME/serve.log" | tr '\n' ' ')" >&2; exit 1; }
    sleep 1
  done
  echo "xenonet-throwaway didn't answer in a minute" >&2
  exit 1
}

# A new run: the service stopped, its state folder and logs gone, the run's
# id set.
peernew() {
  peerstop
  rm -rf "$HOME/peer-state" "$HOME/serve.log" "$HOME/serve.pid"
  printf '%s\n' "$RUN" >"$HOME/run-id"
}

# One fact a line: the interface's MAC and address, and what the process
# uses.
peerfacts() {
  node -e 'const a = (require("os").networkInterfaces()[process.env.LAN_DEV] ?? []).filter((x) => x.family === "IPv4")[0]; console.log("mac=" + a?.mac); console.log("ip=" + a?.address);'
  local pid
  pid="$(peer_pid)"
  if [ -n "$pid" ] && kill -0 "$pid" 2>/dev/null; then echo "serving=$pid"; echo "rss_kb=$(awk '/VmRSS/ {print $2}' "/proc/$pid/status" 2>/dev/null || echo 0)"; else echo "serving="; fi
  echo "run=$(cat "$HOME/run-id" 2>/dev/null || true)"
}

# As root in the peers' cell: iroh-relay at the version RELAY_VERSION, built
# in BUILD_IMAGE the way the VMs build it, into ~/peers-bin (the cell's libc
# is newer than the image's, so it runs there). Skipped when it's there.
peerrelaybuild() {
  local home="/home/$LAB_USER"
  unset XDG_RUNTIME_DIR DBUS_SESSION_BUS_ADDRESS
  if [ "$("$home/peers-bin/iroh-relay" --version 2>/dev/null | awk '{print $2}')" = "$RELAY_VERSION" ]; then
    echo "relay=already"
    return 0
  fi
  mkdir -p "$home/peers-bin" "$home/.cache/peers-cargo/registry" "$home/.cache/peers-cargo/git" "$home/.cache/peers-relay"
  nerdctl run --rm \
    -v "$home/xenonet:/src" -v "$home/peers-bin:/out" -v "$home/.cache/peers-relay:/root/.cargo-relay" \
    -v "$home/.cache/peers-cargo/registry:/usr/local/cargo/registry" -v "$home/.cache/peers-cargo/git:/usr/local/cargo/git" \
    -w /src -e CARGO_TERM_COLOR=never \
    "$BUILD_IMAGE" bash -ec '
      git config --global --add safe.directory "*"
      rustup toolchain install >/dev/null 2>&1
      cargo install -q --locked --features server --root /root/.cargo-relay iroh-relay --version "'"$RELAY_VERSION"'"
      strip -o /out/iroh-relay /root/.cargo-relay/bin/iroh-relay
    '
  chown -R "$LAB_USER:" "$home/peers-bin" "$home/.cache/peers-cargo" "$home/.cache/peers-relay"
  echo "relay=built"
}

# Inside a peer: a request to its own API with its credential alone, which a
# throwaway service takes as the window's. METHOD, API_PATH and BODY name it;
# the answer's status and body are printed. What `xenonet net` refuses to
# ask for itself (naming a mailbox, which the person does) goes this way.
peerapi() {
  METHOD="${METHOD:-POST}" node -e '
    const cred = require("fs").readFileSync(process.env.HOME + "/peer-state/runtime/api-47840.cred", "utf8").trim();
    const m = process.env.METHOD;
    fetch("http://127.0.0.1:47840" + process.env.API_PATH, { method: m, headers: { "x-xenonet-credential": cred, "content-type": "application/json" }, body: m === "GET" ? undefined : process.env.BODY || "{}" })
      .then(async (r) => { console.log(`status=${r.status}`); console.log(await r.text()); })
      .catch((e) => { console.log("status=0"); console.log(String(e)); });
  '
}

# ---------- as root (adytum exec --root) ----------

# What a golden copy needs as root, once: git and what the tools' downloads
# need, the C compiler XenoNet's build needs (SQLite and ring), openssl and
# tcpdump for the relay checks, and linger, so the lab user's XenoNets run
# without a login.
rootsetup() {
  local cmd missing=0
  for cmd in git curl tar xz zstd cc openssl tcpdump; do
    command -v "$cmd" >/dev/null || missing=1
  done
  if [ "$missing" = 1 ]; then
    if command -v apt-get >/dev/null; then
      export DEBIAN_FRONTEND=noninteractive
      apt-get update -q
      apt-get install -y -q --no-install-recommends git curl ca-certificates tar xz-utils zstd gcc libc6-dev openssl tcpdump
    else
      dnf install -y -q --setopt=install_weak_deps=False git-core curl tar xz zstd gcc openssl tcpdump
    fi
  fi
  loginctl enable-linger "$LAB_USER"
  # The user's manager, now rather than at the next boot.
  local i
  for i in $(seq 1 30); do
    [ -S "/run/user/$(id -u "$LAB_USER")/bus" ] && return 0
    sleep 1
  done
  echo "the lab user's systemd didn't start" >&2
  exit 1
}

# The cell's time zone, so the lab's hosts disagree on local time.
zone() {
  timedatectl set-timezone "$ZONE"
}

# Before a golden copy stops: an empty machine id, which systemd fills with
# a new one at each clone's first boot, so no two cells share one.
rootseal() {
  truncate -s 0 /etc/machine-id
  rm -f /var/lib/dbus/machine-id
}

"$STEP"
