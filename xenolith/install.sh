#!/bin/sh
# Installs the newest Xenolith release on macOS or Linux, or updates the one that is there. It asks
# nothing and builds nothing. Options go to `xenolith install` (--wiki-dir <path>, --port N,
# --no-approve):
#
#   curl -fsSL https://raw.githubusercontent.com/willctl/xenonet/main/xenolith/install.sh | sh
#   curl -fsSL https://raw.githubusercontent.com/willctl/xenonet/main/xenolith/install.sh | sh -s -- --no-approve
#
# It checks the archive against the release's SHA256SUMS before it unpacks it. On Windows:
# install.ps1. Once Xenolith is installed, `xenolith update` does the same (cli/src/update_cli.rs).
set -eu

main() {
  fail() { echo "xenolith install: $*" >&2; exit 1; }
  # Only HTTPS, redirects included. XENOLITH_RELEASES is for the tests: a server on this machine.
  case "${XENOLITH_RELEASES:-}" in
    '')
      list='https://api.github.com/repos/willctl/xenonet/releases?per_page=50'
      downloads='https://github.com/willctl/xenonet/releases/download'
      get() { curl -q -fsSL --proto '=https' --proto-redir '=https' --retry 3 --connect-timeout 20 -A xenolith-update "$@"; }
      ;;
    http://127.0.0.1:*)
      list="$XENOLITH_RELEASES/releases" downloads="$XENOLITH_RELEASES/download"
      get() { curl -q -fsSL --noproxy '*' "$@"; }
      ;;
    *) fail 'XENOLITH_RELEASES may only be http://127.0.0.1:<port>' ;;
  esac
  command -v curl >/dev/null || fail 'curl is not installed'
  case "$(uname -s) $(uname -m)" in
    'Darwin arm64') target=darwin-arm64 ;;
    # A terminal under Rosetta says x86_64 on Apple silicon.
    'Darwin x86_64') if [ "$(sysctl -n hw.optional.arm64 2>/dev/null)" = 1 ]; then target=darwin-arm64; else target=darwin-x64; fi ;;
    'Linux x86_64') target=linux-x64 ;;
    *) fail "there is no release for $(uname -s) $(uname -m): build it from source (xenolith/README.md)" ;;
  esac

  releases=$(get "$list") || fail 'could not get the list of releases from GitHub'
  # One field per line, then: the tags of releases that are not prereleases, by number.
  version=$(printf '%s\n' "$releases" | tr ',' '\n' | awk -F'"' '
      /"tag_name":/ { tag = $4 }
      /"prerelease": *false/ && tag ~ /^xenolith-v[0-9]+\.[0-9]+\.[0-9]+$/ { print substr(tag, 11) }
    ' | sort -t. -k1,1n -k2,2n -k3,3n | tail -n 1)
  [ -n "$version" ] || fail 'no published Xenolith release was found'

  tmp=$(mktemp -d "${TMPDIR:-/tmp}/xenolith-install.XXXXXX")
  trap 'rm -rf "$tmp"' EXIT
  trap 'exit 1' HUP INT TERM
  name="xenolith-$version-$target.tar.gz"
  echo "Getting Xenolith $version ($target)"
  get -o "$tmp/SHA256SUMS" "$downloads/xenolith-v$version/SHA256SUMS" || fail "could not get the sums of $version"
  get -o "$tmp/$name" "$downloads/xenolith-v$version/$name" || fail "could not get $name"
  want=$(awk -v f="$name" '{ n = $2; sub(/^\*/, "", n) } n == f { print $1 }' "$tmp/SHA256SUMS")
  if command -v sha256sum >/dev/null; then got=$(sha256sum "$tmp/$name"); else got=$(shasum -a 256 "$tmp/$name"); fi
  [ -n "$want" ] && [ "${got%% *}" = "$want" ] || fail "$name is not what the release's SHA256SUMS says: nothing was installed"
  tar -xf "$tmp/$name" -C "$tmp"
  cd "$tmp/xenolith-$version-$target"
  ./xenolith install "$@" </dev/null
}

# In a function, so a download cut short runs nothing.
main "$@"
