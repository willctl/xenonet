#!/bin/sh
# Installs XenoNet on Linux for your account, or updates it:
#
#   curl -fsSL https://github.com/willctl/xenonet/releases/latest/download/install.sh | sh
#
# It downloads the Tools and the Service of the latest release, checks each
# against the release's SHA256SUMS.txt, and runs the xenonet setup each
# carries, the Tools first, so the service finds their launcher. It needs
# curl or wget, tar, gzip and sha256sum, and no administrator.
set -eu

# Another release's files, for the tests.
from=${XENONET_RELEASE_URL:-https://github.com/willctl/xenonet/releases/latest/download}

die() {
  echo "xenonet: $1" >&2
  exit 1
}

fetch() {
  if command -v curl >/dev/null 2>&1; then
    curl -fsSL "$from/$1" -o "$tmp/$1"
  else
    wget -q "$from/$1" -O "$tmp/$1"
  fi || die "couldn't download $from/$1. Check the connection and try again."
}

# Downloads, checks and unpacks a component, and says its folder and version.
unpacked() {
  line=$(grep -E "^[a-f0-9]{64}  XenoNet-$1-[0-9.]+-linux-$cpu\.tar\.gz\$" "$tmp/SHA256SUMS.txt") ||
    die "the latest XenoNet release has no Linux download for this machine's processor ($cpu)."
  file=${line#*  }
  version=${file#XenoNet-"$1"-}
  version=${version%-linux-*}
  echo "Downloading XenoNet $2 $version..."
  fetch "$file"
  echo "$line" | (cd "$tmp" && sha256sum -c - >/dev/null 2>&1) ||
    die "$file isn't what the release says it is, so nothing was installed from it. Try again."
  dir=$tmp/$1
  mkdir "$dir"
  tar -xzf "$tmp/$file" -C "$dir"
  said=$("$dir/bin/xenonet" --version 2>&1 </dev/null) || die "XenoNet's $2 doesn't run on this system: $said"
}

# In a function, so a script cut short on its way through the pipe does
# nothing.
main() {
  [ "$(uname -s)" = Linux ] || die "this installs XenoNet on Linux. Download it for Windows or macOS from https://github.com/willctl/xenonet/releases/latest"
  cpu=$(uname -m)
  case $cpu in
    x86_64 | amd64) cpu=x64 ;;
    aarch64) cpu=arm64 ;;
  esac
  for need in tar gzip sha256sum; do
    command -v "$need" >/dev/null 2>&1 || die "this needs $need. Install it and try again."
  done
  command -v curl >/dev/null 2>&1 || command -v wget >/dev/null 2>&1 || die "this needs curl or wget. Install one and try again."

  tmp=$(mktemp -d)
  trap 'rm -rf "$tmp"' EXIT
  trap 'exit 1' HUP INT TERM
  fetch SHA256SUMS.txt
  # Both are checked before either is installed.
  unpacked tools Tools
  unpacked service Service
  # The Service's setup says how both stand and what to do next.
  "$tmp/tools/bin/xenonet" setup --json </dev/null >/dev/null
  "$tmp/service/bin/xenonet" setup </dev/null
}

main
