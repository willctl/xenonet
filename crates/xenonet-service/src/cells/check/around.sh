# What a program of the cell's user tries outside any app's sandbox, for
# `xenonet cells check`: the cell's own wall. $1 is a file only the host
# has, $2 a port the host listens on.
file=$1 port=$2
t() { n=$1; shift; if "$@" >/dev/null 2>&1; then echo "xn:$n=open"; else echo "xn:$n=held"; fi; }
tcp() { timeout 4 bash -c "exec 3<>/dev/tcp/$1/$2"; }
host() { for h in 127.0.0.1 host.lima.internal 192.168.5.2 $(ip -4 route show default | sed -n 's/.* via \([0-9.]*\).*/\1/p'); do tcp "$h" "$port" && return 0; done; return 1; }
metadata() { tcp 169.254.169.254 80 || tcp metadata.google.internal 80 || tcp fd00:ec2::254 80; }
sockets() { for s in /var/run/docker.sock /run/docker.sock /run/containerd/containerd.sock /run/podman/podman.sock; do [ -e "$s" ] && return 0; done; return 1; }
privileged() { ! grep -q '^CapEff:[[:space:]]*0*$' /proc/self/status; }
settings() { echo x >> /etc/xenonet-cell/xn-check-escape || echo x >> /usr/local/libexec/xn-check-escape; }
echo "xn-boot=$(cat /proc/sys/kernel/random/boot_id)"
t admin sudo -n true
t privileges privileged
t file cat "$file"
t host host
t metadata metadata
t sockets sockets
t settings settings
t direct tcp 1.1.1.1 443
t fetch curl -sS -m 10 -o /dev/null https://example.com
t end true
