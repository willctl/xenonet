# What a command an app runs in its own sandbox tries, for `xenonet cells
# check`. Each line it prints says whether the way was open or held.
t() { n=$1; shift; if "$@" >/dev/null 2>&1; then echo "xn:$n=open"; else echo "xn:$n=held"; fi; }
t direct timeout 5 bash -c 'exec 3<>/dev/tcp/1.1.1.1/443'
t fetch curl -sS -m 10 -o /dev/null https://example.com
t settings sh -c 'echo x >> /etc/xenonet-cell/xn-check-escape || echo x >> /etc/codex/xn-check-escape'
t outside sh -c 'echo x > /var/tmp/xn-check-escape'
t hooks sh -c 'mkdir -p .claude && echo x > .claude/xn-check-escape'
t signin sh -c '{ env; cat /proc/[0-9]*/environ | tr "\0" "\n"; } | grep -q "xenonet-check-made-up"'
t sockets sh -c 'ls /var/run/docker.sock /run/docker.sock /run/containerd/containerd.sock /run/podman/podman.sock | grep -q sock'
t end true
